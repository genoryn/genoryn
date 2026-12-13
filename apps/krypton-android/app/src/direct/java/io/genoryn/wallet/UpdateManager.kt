package io.genoryn.wallet

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.Settings
import android.os.SystemClock
import android.util.AtomicFile
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import androidx.core.content.FileProvider
import org.json.JSONObject
import java.io.File
import java.net.URL
import java.security.MessageDigest
import java.util.concurrent.ConcurrentHashMap
import javax.net.ssl.HttpsURLConnection

/** Pure policy, shared by discovery and download. Version is bound into the signed filename. */
object UpdatePolicy {
    fun versionCode(version: String): Long {
        require(Regex("(?:0|[1-9][0-9]{0,2})\\.(?:0|[1-9][0-9]{0,2})\\.(?:0|[1-9][0-9]{0,2})").matches(version)) { "Invalid release version" }
        val p = version.split('.').map(String::toLong)
        return p[0] * 1_000_000 + p[1] * 1_000 + p[2]
    }
    fun checksum(manifest: String, filename: String): String {
        require(Regex("genoryn-krypton-[0-9]+\\.[0-9]+\\.[0-9]+-android\\.apk").matches(filename)) { "Invalid Android filename" }
        val entries = manifest.lineSequence().filter { it.isNotBlank() }.map { line ->
            val match = Regex("^([0-9a-f]{64})  ([^/\\\\]+)$").matchEntire(line)
                ?: error("Invalid signed checksum manifest")
            match.groupValues[2] to match.groupValues[1]
        }.toList()
        require(entries.map { it.first }.distinct().size == entries.size) { "Duplicate signed filename" }
        return entries.singleOrNull { it.first == filename }?.second ?: error("Android package is not signed by this release")
    }
}

/**
 * Direct-distribution updater. GitHub hosts files but is not a trust root:
 * both project PQ signatures, SHA-256 and the installed Android signer must match.
 * No access token, wallet key, address or balance is sent with update requests.
 */
class UpdateManager(context: Context) {
    private val context = context.applicationContext
    private val verified = ConcurrentHashMap<String, UpdateInfo>()
    private val directory get() = File(context.cacheDir, "updates").apply { mkdirs() }
    private val prefs = context.getSharedPreferences("updates", Context.MODE_PRIVATE)

    fun shouldCheck(): Boolean = !BuildConfig.DEBUG &&
        System.currentTimeMillis() - prefs.getLong("checked", 0) >= 6 * 60 * 60 * 1000L

    fun check(): UpdateInfo? {
        if (BuildConfig.DEBUG) return null
        val json = JSONObject(String(fetch("https://api.github.com/repos/genoryn/genoryn/releases/latest", 1024 * 1024), Charsets.UTF_8))
        require(!json.optBoolean("draft") && !json.optBoolean("prerelease")) { "This is not a stable release" }
        val tag = json.getString("tag_name")
        require(tag.startsWith("v")) { "Invalid release tag" }
        val version = tag.removePrefix("v")
        val code = UpdatePolicy.versionCode(version)
        if (code <= installed().longVersionCode) {
            prefs.edit().putLong("checked", System.currentTimeMillis()).apply()
            return null
        }
        val name = "genoryn-krypton-" + version + "-android.apk"
        val assets = json.getJSONArray("assets")
        val downloads = mutableMapOf<String, String>()
        for (i in 0 until assets.length()) {
            val asset = assets.getJSONObject(i)
            val key = asset.getString("name")
            require(!downloads.containsKey(key)) { "Duplicate release asset" }
            downloads[key] = asset.getString("browser_download_url")
        }
        // A desktop-only release is not an Android update.
        val apk = downloads[name] ?: run {
            prefs.edit().putLong("checked", System.currentTimeMillis()).apply()
            return null
        }
        val base = "https://github.com/genoryn/genoryn/releases/download/" + tag + "/"
        fun source(name: String): String {
            val url = downloads[name] ?: error("Release signature is missing")
            require(url == base + name) { "Unexpected release location" }
            return url
        }
        require(apk == base + name) { "Unexpected Android package location" }
        val manifest = String(fetch(source("SHA256SUMS"), 1024 * 1024), Charsets.UTF_8)
        val signature = String(fetch(source("SHA256SUMS.sig"), 256 * 1024), Charsets.UTF_8)
        val result = JSONObject(NativeBridge.verifyUpdate(manifest, signature))
        check(result.optBoolean("ok")) { "Release signature is invalid: update refused" }
        val hash = UpdatePolicy.checksum(manifest, name)
        val info = UpdateInfo(version, code, name, apk, hash)
        val metadata = JSONObject().put("version", version).put("manifest", manifest).put("signature", signature)
        val atomic = AtomicFile(File(directory, "release.json"))
        val stream = atomic.startWrite()
        try { stream.write(metadata.toString().toByteArray(Charsets.UTF_8)); atomic.finishWrite(stream) }
        catch (e: Exception) { atomic.failWrite(stream); throw e }
        prefs.edit().putLong("checked", System.currentTimeMillis()).apply()
        return info
    }

    /** Restores only a package authenticated again with the embedded release key and APK signer. */
    fun cachedUpdate(): Pair<UpdateInfo, File>? {
        if (BuildConfig.DEBUG) return null
        return runCatching {
            val metadata = AtomicFile(File(directory, "release.json"))
            val bytes = metadata.openRead().use { input ->
                val output = java.io.ByteArrayOutputStream()
                val buffer = ByteArray(8192)
                while (true) {
                    val n = input.read(buffer)
                    if (n < 0) break
                    require(output.size() + n <= 1300 * 1024) { "Cached update metadata too large" }
                    output.write(buffer, 0, n)
                }
                output.toByteArray()
            }
            val json = JSONObject(String(bytes, Charsets.UTF_8))
            val version = json.getString("version")
            val code = UpdatePolicy.versionCode(version)
            require(code > installed().longVersionCode)
            val manifest = json.getString("manifest")
            val signature = json.getString("signature")
            check(JSONObject(NativeBridge.verifyUpdate(manifest, signature)).optBoolean("ok"))
            val name = "genoryn-krypton-" + version + "-android.apk"
            val info = UpdateInfo(version, code, name,
                "https://github.com/genoryn/genoryn/releases/download/v" + version + "/" + name,
                UpdatePolicy.checksum(manifest, name))
            val file = File(directory, name)
            require(file.isFile && file.length() <= 160L * 1024 * 1024 && sha256(file) == info.sha256)
            verifyArchive(file, info)
            verified[file.canonicalPath] = info
            info to file
        }.getOrNull()
    }

    fun download(info: UpdateInfo): File {
        require(info.versionCode == UpdatePolicy.versionCode(info.version)) { "Invalid update version" }
        require(info.assetName == "genoryn-krypton-" + info.version + "-android.apk") { "Invalid update name" }
        require(info.url == "https://github.com/genoryn/genoryn/releases/download/v" + info.version + "/" + info.assetName) { "Unexpected download location" }
        val dest = File(directory, info.assetName)
        if (dest.isFile && dest.length() <= 160L * 1024 * 1024 && sha256(dest) == info.sha256) {
            verifyArchive(dest, info)
            verified[dest.canonicalPath] = info
            return dest
        }
        val temporary = File.createTempFile("download-", ".part", directory)
        try {
            val deadline = SystemClock.elapsedRealtime() + 10 * 60 * 1000L
            val connection = connect(info.url)
            try {
                val limit = 160L * 1024 * 1024
                require(connection.contentLengthLong <= limit) { "Download too large" }
                val hash = MessageDigest.getInstance("SHA-256")
                var count = 0L
                connection.inputStream.use { input ->
                    temporary.outputStream().use { output ->
                        val buffer = ByteArray(64 * 1024)
                        while (true) {
                            check(SystemClock.elapsedRealtime() < deadline) { "Update download timed out" }
                            val n = input.read(buffer)
                            if (n < 0) break
                            count += n
                            require(count <= limit) { "Download too large" }
                            output.write(buffer, 0, n)
                            hash.update(buffer, 0, n)
                        }
                        output.fd.sync()
                    }
                }
                require(hex(hash.digest()) == info.sha256) { "Download checksum is invalid: update refused" }
            } finally { connection.disconnect() }
            verifyArchive(temporary, info)
            if (dest.exists()) check(dest.delete()) { "Cannot replace downloaded update" }
            check(temporary.renameTo(dest)) { "Cannot save downloaded update" }
            verified[dest.canonicalPath] = info
            return dest
        } finally { temporary.delete() }
    }

    /** Called on the main thread after download. False means install permission was requested. */
    suspend fun install(activity: Activity, file: File): Boolean {
        withContext(Dispatchers.IO) {
            val path = file.canonicalPath
            val info = verified[path] ?: error("Download and verify the update first")
            require(file.canonicalFile.parentFile == directory.canonicalFile) { "Unexpected update file" }
            require(file.exists() && sha256(file) == info.sha256) { "Update changed since verification" }
            verifyArchive(file, info)
        }
        return withContext(Dispatchers.Main) {
            if (!context.packageManager.canRequestPackageInstalls()) {
                activity.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + context.packageName)))
                return@withContext false
            }
            val uri = FileProvider.getUriForFile(context, context.packageName + ".files", file)
            activity.startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(uri, "application/vnd.android.package-archive")
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION))
            true
        }
    }

    @Suppress("DEPRECATION")
    private fun installed() = context.packageManager.getPackageInfo(context.packageName, PackageManager.GET_SIGNING_CERTIFICATES)

    @Suppress("DEPRECATION")
    private fun verifyArchive(file: File, info: UpdateInfo) {
        val candidate = context.packageManager.getPackageArchiveInfo(file.absolutePath, PackageManager.GET_SIGNING_CERTIFICATES)
            ?: error("Android package cannot be read")
        require(candidate.packageName == context.packageName) { "Android package identity does not match" }
        require(candidate.longVersionCode == info.versionCode && candidate.versionName == info.version) { "Android package version does not match the signed release" }
        require(candidate.longVersionCode > installed().longVersionCode) { "Refusing an old Android package" }
        require((candidate.applicationInfo?.flags ?: ApplicationInfo.FLAG_DEBUGGABLE) and ApplicationInfo.FLAG_DEBUGGABLE == 0) { "Refusing a debug package" }
        val expected = installed().signingInfo?.apkContentsSigners?.map { hex(MessageDigest.getInstance("SHA-256").digest(it.toByteArray())) }?.toSet()
        val actual = candidate.signingInfo?.apkContentsSigners?.map { hex(MessageDigest.getInstance("SHA-256").digest(it.toByteArray())) }?.toSet()
        require(!expected.isNullOrEmpty() && expected == actual) { "Android signing certificate does not match" }
    }

    private fun fetch(url: String, max: Int): ByteArray {
        val deadline = SystemClock.elapsedRealtime() + 60_000L
        val connection = connect(url)
        try {
            require(connection.contentLengthLong <= max) { "Update response too large" }
            return connection.inputStream.use { input ->
                val output = java.io.ByteArrayOutputStream()
                val buffer = ByteArray(8192)
                while (true) {
                    check(SystemClock.elapsedRealtime() < deadline) { "Update request timed out" }
                    val n = input.read(buffer)
                    if (n < 0) break
                    require(output.size() + n <= max) { "Update response too large" }
                    output.write(buffer, 0, n)
                }
                output.toByteArray()
            }
        } finally { connection.disconnect() }
    }

    private fun connect(initial: String): HttpsURLConnection {
        var current = URL(initial)
        repeat(5) {
            require(current.protocol == "https" && current.userInfo == null && current.port in listOf(-1, 443)) { "Unsafe update URL" }
            require(current.host in setOf("api.github.com", "github.com", "release-assets.githubusercontent.com", "objects.githubusercontent.com")) { "Unexpected update host" }
            val c = (current.openConnection() as HttpsURLConnection).apply {
                instanceFollowRedirects = false
                connectTimeout = 20000
                readTimeout = 60000
                setRequestProperty("User-Agent", "Genoryn-Android/" + BuildConfig.VERSION_NAME)
                setRequestProperty("Accept", "application/vnd.github+json")
            }
            val code = c.responseCode
            if (code in listOf(301, 302, 303, 307, 308)) {
                val location = c.getHeaderField("Location") ?: error("Empty update redirect")
                c.disconnect()
                current = URL(current, location)
            } else {
                if (code != 200) { c.disconnect(); error("Update server returned " + code) }
                return c
            }
        }
        error("Too many update redirects")
    }

    private fun sha256(file: File): String {
        val digest = MessageDigest.getInstance("SHA-256")
        file.inputStream().use { input ->
            val buffer = ByteArray(64 * 1024)
            while (true) { val n = input.read(buffer); if (n < 0) break; digest.update(buffer, 0, n) }
        }
        return hex(digest.digest())
    }

    private fun hex(bytes: ByteArray) = bytes.joinToString("") { "%02x".format(it.toInt() and 255) }
}

