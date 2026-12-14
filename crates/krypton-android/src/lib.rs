//! JNI boundary for io.genoryn.wallet.NativeBridge.
//! Every entry returns {"ok":true,"data":...} or {"ok":false,"error":"..."}.
//! Calls block their caller: Kotlin must use background threads, including for close().
mod host;
mod runtime;
mod telemetry;
mod update;

use anyhow::{Context, Result};
use jni::JNIEnv;
use jni::objects::{JClass, JString};
use jni::sys::jstring;
use serde_json::{Value, json};
use std::panic::{AssertUnwindSafe, catch_unwind};
use zeroize::{Zeroize, Zeroizing};

fn input(env: &mut JNIEnv<'_>, value: &JString<'_>) -> Result<Zeroizing<String>> {
    Ok(Zeroizing::new(
        env.get_string(value)
            .context("invalid native string argument")?
            .into(),
    ))
}

fn wipe(value: &mut Value) {
    match value {
        Value::String(s) => s.zeroize(),
        Value::Array(values) => values.iter_mut().for_each(wipe),
        Value::Object(values) => values.values_mut().for_each(wipe),
        _ => (),
    }
}

fn output(env: &mut JNIEnv<'_>, f: impl FnOnce(&mut JNIEnv<'_>) -> Result<Value>) -> jstring {
    // Android has no useful recovery from a Rust panic. Never print panic payloads, which
    // might contain data derived from a user request; callers receive a fixed error.
    #[cfg(target_os = "android")]
    {
        static HOOK: std::sync::Once = std::sync::Once::new();
        HOOK.call_once(|| std::panic::set_hook(Box::new(|_| {})));
    }
    let result = catch_unwind(AssertUnwindSafe(|| f(env)));
    let mut envelope = match result {
        Ok(Ok(value)) => json!({ "ok": true, "data": value }),
        Ok(Err(error)) => json!({ "ok": false, "error": error.to_string() }),
        Err(_) => {
            json!({ "ok": false, "error": "The wallet engine stopped. Reopen the app and check History before retrying a payment." })
        }
    };
    let encoded = Zeroizing::new(envelope.to_string());
    wipe(&mut envelope);
    // new_string fails only with a VM exception (for example out of memory). Preserve it;
    // the caller must treat a Java/JNI exception as an ambiguous action, never retry a send.
    env.new_string(encoded.as_str())
        .map(JString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_genoryn_wallet_NativeBridge_initialize(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
    network: JString,
) -> jstring {
    output(&mut env, |env| {
        runtime::initialize(&input(env, &data_dir)?, &input(env, &network)?)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_genoryn_wallet_NativeBridge_request(
    mut env: JNIEnv,
    _class: JClass,
    method: JString,
    path: JString,
    body: JString,
) -> jstring {
    output(&mut env, |env| {
        let method = input(env, &method)?.to_string();
        let path = input(env, &path)?.to_string();
        let body = input(env, &body)?;
        runtime::request(method, path, body)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_genoryn_wallet_NativeBridge_tick(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    output(&mut env, |_| runtime::tick())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_genoryn_wallet_NativeBridge_close(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    output(&mut env, |_| runtime::close())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_genoryn_wallet_NativeBridge_verifyUpdate(
    mut env: JNIEnv,
    _class: JClass,
    manifest: JString,
    signature: JString,
) -> jstring {
    output(&mut env, |env| {
        update::verify(&input(env, &manifest)?, &input(env, &signature)?)
    })
}

#[cfg(test)]
mod devnet;

#[cfg(test)]
mod mainnet_probe;
