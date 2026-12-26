package com.amrizaladhetiya.tlpack.data

import android.content.Context
import android.content.SharedPreferences
import com.amrizaladhetiya.tlpack.model.AiProviderPreset
import com.amrizaladhetiya.tlpack.model.TranslationTone

/**
 * Lightweight local settings store for TLPack Android (`SharedPreferences`).
 */
class TlpackPrefs(context: Context) {
    private val prefs: SharedPreferences =
        context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    var tone: TranslationTone
        get() = TranslationTone.fromKey(prefs.getString(KEY_TONE, TranslationTone.CASUAL.key))
        set(value) {
            prefs.edit().putString(KEY_TONE, value.key).apply()
        }

    var provider: AiProviderPreset
        get() = AiProviderPreset.fromKey(prefs.getString(KEY_PROVIDER, AiProviderPreset.INSTANT.key))
        set(value) {
            prefs.edit().putString(KEY_PROVIDER, value.key).apply()
        }

    var groqApiKey: String
        get() = prefs.getString(KEY_GROQ_API_KEY, "").orEmpty()
        set(value) {
            prefs.edit().putString(KEY_GROQ_API_KEY, value.trim()).apply()
        }

    var geminiApiKey: String
        get() = prefs.getString(KEY_GEMINI_API_KEY, "").orEmpty()
        set(value) {
            prefs.edit().putString(KEY_GEMINI_API_KEY, value.trim()).apply()
        }

    var bubbleSnapRight: Boolean
        get() = prefs.getBoolean(KEY_BUBBLE_SNAP_RIGHT, true)
        set(value) {
            prefs.edit().putBoolean(KEY_BUBBLE_SNAP_RIGHT, value).apply()
        }

    var bubbleYRatio: Float
        get() = prefs.getFloat(KEY_BUBBLE_Y_RATIO, 0.35f).coerceIn(0.05f, 0.85f)
        set(value) {
            prefs.edit().putFloat(KEY_BUBBLE_Y_RATIO, value.coerceIn(0.05f, 0.85f)).apply()
        }

    fun getApiKey(preset: AiProviderPreset): String =
        when (preset) {
            AiProviderPreset.INSTANT -> ""
            AiProviderPreset.GROQ -> groqApiKey
            AiProviderPreset.GEMINI -> geminiApiKey
        }

    fun setApiKey(preset: AiProviderPreset, key: String) {
        when (preset) {
            AiProviderPreset.INSTANT -> Unit
            AiProviderPreset.GROQ -> groqApiKey = key
            AiProviderPreset.GEMINI -> geminiApiKey = key
        }
    }

    companion object {
        private const val PREFS_NAME = "tlpack_prefs"
        private const val KEY_TONE = "tone"
        private const val KEY_PROVIDER = "provider"
        private const val KEY_GROQ_API_KEY = "groq_api_key"
        private const val KEY_GEMINI_API_KEY = "gemini_api_key"
        private const val KEY_BUBBLE_SNAP_RIGHT = "bubble_snap_right"
        private const val KEY_BUBBLE_Y_RATIO = "bubble_y_ratio"
    }
}
