//! The JavaScript side: the extension passes an object with `http(req)`, `get(key)`,
//! `set(key, bytes)`, `delete(key)`, `now()` and optionally `sleep(ms)`, and calls `handle`
//! and `tick`. `http` gets `{method, url, headers: [[k, v]], body?: Uint8Array, timeout,
//! maxBytes}` and resolves to `{status, body: Uint8Array}`.

use crate::Engine;
use crate::host::{Host, HttpRequest, HttpResponse};
use anyhow::{Result, anyhow};
use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = error)]
    fn console_error(s: &str);
}

/// A panic in the worker ends in an `unreachable` trap that says nothing: its message and
/// place go to the console first.
fn panic_hook() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        std::panic::set_hook(Box::new(|info| {
            console_error(&format!("krypton-web panicked: {info}"));
        }));
    });
}

pub struct JsHost {
    obj: Object,
}

fn js_err(e: JsValue) -> anyhow::Error {
    anyhow!(e.as_string().unwrap_or_else(|| format!("{e:?}")))
}

impl JsHost {
    fn method(&self, name: &str) -> Result<Function> {
        Reflect::get(&self.obj, &JsValue::from_str(name))
            .map_err(js_err)?
            .dyn_into::<Function>()
            .map_err(|_| anyhow!("the host has no {name}()"))
    }

    async fn call(&self, name: &str, args: &[JsValue]) -> Result<JsValue> {
        let f = self.method(name)?;
        let list = Array::new();
        for a in args {
            list.push(a);
        }
        let out = f.apply(&self.obj, &list).map_err(js_err)?;
        match out.dyn_into::<Promise>() {
            Ok(p) => JsFuture::from(p).await.map_err(js_err),
            Err(v) => Ok(v),
        }
    }
}

impl Host for JsHost {
    async fn http(&self, req: HttpRequest) -> Result<HttpResponse> {
        // Every request of the engine (the Exchange's too) goes through here: nowhere but
        // https, or http to this computer.
        anyhow::ensure!(
            crate::request_ok(&req.url),
            "only https:// addresses are reached: {}",
            req.url
        );
        let max = req.max_bytes as usize;
        let o = Object::new();
        let set = |k: &str, v: JsValue| Reflect::set(&o, &JsValue::from_str(k), &v).map(|_| ());
        set("method", req.method.into()).map_err(js_err)?;
        set("url", req.url.into()).map_err(js_err)?;
        let headers = Array::new();
        for (k, v) in req.headers {
            headers.push(&Array::of2(&k.into(), &v.into()));
        }
        set("headers", headers.into()).map_err(js_err)?;
        if let Some(b) = req.body {
            set("body", Uint8Array::from(b.as_slice()).into()).map_err(js_err)?;
        }
        set("timeout", req.timeout_ms.into()).map_err(js_err)?;
        set("maxBytes", req.max_bytes.into()).map_err(js_err)?;
        let r = self.call("http", &[o.into()]).await?;
        let status = Reflect::get(&r, &"status".into())
            .map_err(js_err)?
            .as_f64()
            .ok_or_else(|| anyhow!("the host gave no status"))? as u16;
        let body = Uint8Array::new(&Reflect::get(&r, &"body".into()).map_err(js_err)?);
        anyhow::ensure!(body.length() as usize <= max, "response too large");
        Ok(HttpResponse {
            status,
            body: body.to_vec(),
        })
    }

    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        let v = self.call("get", &[key.into()]).await?;
        Ok((!v.is_null() && !v.is_undefined()).then(|| Uint8Array::new(&v).to_vec()))
    }

    async fn set(&self, key: &str, value: &[u8]) -> Result<()> {
        self.call("set", &[key.into(), Uint8Array::from(value).into()])
            .await
            .map(|_| ())
    }

    async fn delete(&self, key: &str) -> Result<()> {
        self.call("delete", &[key.into()]).await.map(|_| ())
    }

    fn now_ms(&self) -> u64 {
        js_sys::Date::now() as u64
    }

    async fn sleep(&self, ms: u32) {
        // The host's own `sleep(ms)` if it has one, else the global setTimeout.
        if self.method("sleep").is_ok() {
            let _ = self.call("sleep", &[ms.into()]).await;
            return;
        }
        let Ok(set_timeout) = Reflect::get(&js_sys::global(), &"setTimeout".into())
            .and_then(|f| f.dyn_into::<Function>())
        else {
            return;
        };
        let p = Promise::new(&mut |resolve, _| {
            let _ = set_timeout.call2(&JsValue::NULL, &resolve, &ms.into());
        });
        let _ = JsFuture::from(p).await;
    }
}

#[wasm_bindgen]
pub struct WebEngine {
    inner: Engine<JsHost>,
}

#[wasm_bindgen]
impl WebEngine {
    /// An engine for mainnet.
    #[wasm_bindgen(constructor)]
    pub fn new(host: Object) -> WebEngine {
        panic_hook();
        WebEngine {
            inner: Engine::new(JsHost { obj: host }),
        }
    }

    /// An engine for `network` ("mainnet", "testnet" or "devnet").
    #[wasm_bindgen(js_name = forNetwork)]
    pub fn for_network(host: Object, network: &str) -> Result<WebEngine, JsValue> {
        let n = krypton_core::Network::parse(network)
            .ok_or_else(|| JsValue::from_str("unknown network"))?;
        panic_hook();
        Ok(WebEngine {
            inner: Engine::with_network(JsHost { obj: host }, n),
        })
    }

    /// Answers one `/api/...` request; resolves to the JSON text of the answer, or rejects
    /// with the error message.
    pub async fn handle(
        &self,
        method: String,
        path: String,
        body: String,
    ) -> Result<String, JsValue> {
        // The body may hold passwords: its text is wiped once parsed.
        let mut text = zeroize::Zeroizing::new(body);
        let body = if text.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_str(&text).map_err(|_| JsValue::from_str("the request is not JSON"))?
        };
        zeroize::Zeroize::zeroize(&mut *text);
        self.inner
            .handle(&method, &path, body)
            .await
            .map(|v| v.to_string())
            .map_err(|e| JsValue::from_str(&format!("{e:#}")))
    }

    pub async fn tick(&self) -> Result<(), JsValue> {
        self.inner
            .tick()
            .await
            .map_err(|e| JsValue::from_str(&format!("{e:#}")))
    }
}
