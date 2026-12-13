package io.genoryn.wallet

/** The Rust engine owns keys and wallet files. Never invoke this bridge on the UI thread. */
object NativeBridge {
    init { System.loadLibrary("krypton_android") }
    @JvmStatic external fun initialize(dataDir: String, network: String): String
    @JvmStatic external fun request(method: String, path: String, body: String): String
    @JvmStatic external fun tick(): String
    @JvmStatic external fun close(): String
    @JvmStatic external fun verifyUpdate(manifest: String, signature: String): String
}
