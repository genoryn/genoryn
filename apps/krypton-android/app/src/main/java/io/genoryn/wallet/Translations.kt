package io.genoryn.wallet

import android.content.Context
import org.json.JSONObject
import java.util.Locale

/** Built from the repository's desktop/extension catalogs and complete mobile additions. */
class Translations(context: Context, val code: String) {
    private val catalog = runCatching {
        context.assets.open("locales/$code.json").bufferedReader().use { JSONObject(it.readText()) }
    }.getOrDefault(JSONObject())
    private val text = catalog.optJSONObject("text") ?: JSONObject()
    private val messages = catalog.optJSONArray("rust")
    val locale: Locale = Locale.forLanguageTag(if (code == "zh-cn") "zh-CN" else code)

    fun t(english: String, vararg values: Pair<String, Any>): String {
        var result = text.optString(english).ifBlank { english }
        values.forEach { (key, value) -> result = result.replace("{$key}", value.toString()) }
        return result.replace("**", "")
    }

    fun error(message: String): String = translateMessage(message, 0)
    private fun translateMessage(message: String, depth: Int): String {
        if (depth > 2) return message
        // Most notices (including payment feedback) already have an exact
        // translation. Avoid compiling every error pattern on each UI refresh.
        if (text.has(message)) return t(message)
        for (i in 0 until (messages?.length() ?: 0)) {
            val entry = messages?.optJSONArray(i) ?: continue
            val source = entry.optString(0)
            if (!source.contains(SLOT)) {
                if (source == message) return entry.optString(1)
                continue
            }
            val slots = SLOT.findAll(source).toList()
            var index = 0
            val pattern = buildString {
                append("^")
                slots.forEach { match -> append(Regex.escape(source.substring(index, match.range.first))); append("([\\s\\S]+?)"); index = match.range.last + 1 }
                append(Regex.escape(source.substring(index))); append("$")
            }
            val match = Regex(pattern).matchEntire(message) ?: continue
            var translated = entry.optString(1)
            slots.forEachIndexed { n, slot -> translated = translated.replace(slot.value, translateMessage(match.groupValues[n + 1], depth + 1)) }
            return translated
        }
        return t(message)
    }

    companion object {
        private val SLOT = Regex("\\{[0-9]+\\}")
        val languages = linkedMapOf("en" to "English", "de" to "Deutsch", "fr" to "Français", "es" to "Español", "pt" to "Português", "ru" to "Русский", "tr" to "Türkçe", "zh-cn" to "简体中文", "ja" to "日本語", "ko" to "한국어")
        fun deviceLanguage(): String {
            val locale = Locale.getDefault()
            val code = if (locale.language == "zh" && locale.country !in setOf("TW", "HK", "MO")) "zh-cn" else locale.language
            return code.takeIf(languages::containsKey) ?: "en"
        }
    }
}
