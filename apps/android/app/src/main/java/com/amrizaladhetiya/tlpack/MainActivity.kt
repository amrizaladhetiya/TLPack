package com.amrizaladhetiya.tlpack

import android.Manifest
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.view.View
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import com.amrizaladhetiya.tlpack.capture.TlpackCaptureAccessibilityService
import com.amrizaladhetiya.tlpack.data.TlpackPrefs
import com.amrizaladhetiya.tlpack.databinding.ActivityMainBinding
import com.amrizaladhetiya.tlpack.model.AiProviderPreset
import com.amrizaladhetiya.tlpack.model.TranslationTone
import com.amrizaladhetiya.tlpack.model.maskApiKey
import com.amrizaladhetiya.tlpack.model.sanitizeClipboardApiKey
import com.amrizaladhetiya.tlpack.service.OverlayService
import com.amrizaladhetiya.tlpack.service.OverlayServiceState
import com.amrizaladhetiya.tlpack.translate.TranslationEngine
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

/**
 * Dark Mode Dashboard matching TLPack Windows v1.0.
 * Manages overlay/notification permissions, Floating Bubble toggle, tone, free AI presets,
 * live "Tes Key" validation, and in-memory translation cache clearing.
 */
class MainActivity : AppCompatActivity() {
    private lateinit var binding: ActivityMainBinding
    private lateinit var prefs: TlpackPrefs
    private val keyTestExecutor: ExecutorService = Executors.newSingleThreadExecutor()

    private var isUpdatingUi = false
    private var pendingStartAfterOverlayGrant = false
    private var pendingAutoMangaAfterOverlayGrant = false
    private var isTestingKey = false
    private var aiTestMessage: String? = null
    private var aiTestIsError: Boolean = false

    private val overlayPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult(),
    ) {
        val granted = Settings.canDrawOverlays(this)
        refreshUi()
        if (granted && pendingStartAfterOverlayGrant) {
            val enableAuto = pendingAutoMangaAfterOverlayGrant
            pendingStartAfterOverlayGrant = false
            pendingAutoMangaAfterOverlayGrant = false
            startBubbleWithNotificationCheck(enableAutoManga = enableAuto)
        } else {
            pendingStartAfterOverlayGrant = false
            pendingAutoMangaAfterOverlayGrant = false
        }
    }

    private val notificationPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) {
        refreshUi()
        if (pendingStartAfterOverlayGrant && Settings.canDrawOverlays(this)) {
            val enableAuto = pendingAutoMangaAfterOverlayGrant
            pendingStartAfterOverlayGrant = false
            pendingAutoMangaAfterOverlayGrant = false
            if (enableAuto) {
                OverlayService.setAutoManga(this, true)
            } else {
                OverlayService.start(this)
            }
        }
    }

    private val serviceStateListener: (Boolean) -> Unit = {
        runOnUiThread { refreshUi() }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        binding = ActivityMainBinding.inflate(layoutInflater)
        setContentView(binding.root)

        prefs = TlpackPrefs(this)
        setupListeners()
        refreshUi()
    }

    override fun onStart() {
        super.onStart()
        OverlayServiceState.addListener(serviceStateListener)
    }

    override fun onResume() {
        super.onResume()
        refreshUi()
    }

    override fun onStop() {
        OverlayServiceState.removeListener(serviceStateListener)
        super.onStop()
    }

    override fun onDestroy() {
        keyTestExecutor.shutdownNow()
        super.onDestroy()
    }

    private fun setupListeners() {
        binding.btnGrantPermission.setOnClickListener {
            when {
                !Settings.canDrawOverlays(this) -> {
                    pendingStartAfterOverlayGrant = false
                    openOverlaySettings()
                }
                !hasNotificationPermission() -> requestNotificationPermission()
            }
        }

        binding.switchMaster.setOnCheckedChangeListener { _, isChecked ->
            if (isUpdatingUi) return@setOnCheckedChangeListener
            if (isChecked) {
                if (!Settings.canDrawOverlays(this)) {
                    pendingStartAfterOverlayGrant = true
                    pendingAutoMangaAfterOverlayGrant = false
                    isUpdatingUi = true
                    binding.switchMaster.isChecked = false
                    isUpdatingUi = false
                    Toast.makeText(
                        this,
                        getString(R.string.msg_overlay_required),
                        Toast.LENGTH_LONG,
                    ).show()
                    openOverlaySettings()
                } else {
                    startBubbleWithNotificationCheck(enableAutoManga = false)
                }
            } else {
                OverlayService.stop(this)
                refreshUi()
            }
        }

        binding.switchAutoManga.setOnCheckedChangeListener { _, isChecked ->
            if (isUpdatingUi) return@setOnCheckedChangeListener
            if (isChecked) {
                if (!Settings.canDrawOverlays(this)) {
                    pendingStartAfterOverlayGrant = true
                    pendingAutoMangaAfterOverlayGrant = true
                    isUpdatingUi = true
                    binding.switchAutoManga.isChecked = false
                    isUpdatingUi = false
                    Toast.makeText(
                        this,
                        getString(R.string.msg_overlay_required),
                        Toast.LENGTH_LONG,
                    ).show()
                    openOverlaySettings()
                } else {
                    startBubbleWithNotificationCheck(enableAutoManga = true)
                }
            } else {
                OverlayService.setAutoManga(this, false)
                refreshUi()
            }
        }

        binding.btnOpenAccessibility.setOnClickListener {
            runCatching {
                startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
            }.onFailure {
                Toast.makeText(this, getString(R.string.msg_settings_error), Toast.LENGTH_SHORT)
                    .show()
            }
        }

        binding.btnOpenAppInfo.setOnClickListener {
            runCatching {
                startActivity(
                    Intent(
                        Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                        Uri.parse("package:$packageName"),
                    ),
                )
            }.onFailure {
                Toast.makeText(this, getString(R.string.msg_settings_error), Toast.LENGTH_SHORT)
                    .show()
            }
        }

        binding.optToneCasual.setOnClickListener {
            prefs.tone = TranslationTone.CASUAL
            refreshUi()
        }
        binding.optTonePolished.setOnClickListener {
            prefs.tone = TranslationTone.POLISHED
            refreshUi()
        }

        binding.optProviderInstant.setOnClickListener {
            prefs.provider = AiProviderPreset.INSTANT
            aiTestMessage = null
            refreshUi()
        }
        binding.optProviderGroq.setOnClickListener {
            prefs.provider = AiProviderPreset.GROQ
            aiTestMessage = null
            refreshUi()
        }
        binding.optProviderGemini.setOnClickListener {
            prefs.provider = AiProviderPreset.GEMINI
            aiTestMessage = null
            refreshUi()
        }

        binding.btnGetFreeKey.setOnClickListener {
            val url = prefs.provider.consoleUrl ?: return@setOnClickListener
            runCatching {
                startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
            }.onFailure {
                Toast.makeText(this, getString(R.string.msg_browser_error), Toast.LENGTH_SHORT)
                    .show()
            }
        }

        binding.btnPasteKey.setOnClickListener {
            pasteApiKeyFromClipboard()
        }

        binding.btnTestKey.setOnClickListener {
            runApiKeyTest()
        }

        binding.btnClearKey.setOnClickListener {
            val preset = prefs.provider
            if (preset.isAi) {
                prefs.setApiKey(preset, "")
                aiTestMessage = null
                Toast.makeText(this, getString(R.string.msg_key_cleared), Toast.LENGTH_SHORT).show()
                refreshUi()
            }
        }

        binding.btnClearCache.setOnClickListener {
            val cleared = TranslationEngine.clearCache()
            Toast.makeText(
                this,
                getString(R.string.msg_cache_cleared, cleared),
                Toast.LENGTH_SHORT,
            ).show()
            refreshUi()
        }
    }

    private fun runApiKeyTest() {
        val provider = prefs.provider
        if (!provider.isAi || isTestingKey) return
        val key = prefs.getApiKey(provider)
        if (key.isEmpty()) {
            aiTestIsError = true
            aiTestMessage = getString(R.string.ai_key_empty)
            refreshUi()
            return
        }

        isTestingKey = true
        aiTestIsError = false
        aiTestMessage = getString(R.string.ai_test_running)
        refreshUi()

        val tone = prefs.tone
        keyTestExecutor.execute {
            val result = TranslationEngine.testProviderKey(provider, key, tone)
            runOnUiThread {
                if (isDestroyed || isFinishing) return@runOnUiThread
                isTestingKey = false
                if (prefs.provider == provider) {
                    if (result.isSuccess) {
                        aiTestIsError = false
                        aiTestMessage = getString(R.string.ai_test_ok, result.getOrThrow())
                    } else {
                        aiTestIsError = true
                        aiTestMessage = getString(
                            R.string.ai_test_fail,
                            result.exceptionOrNull()?.message ?: "network error",
                        )
                    }
                }
                refreshUi()
            }
        }
    }

    private fun startBubbleWithNotificationCheck(enableAutoManga: Boolean = false) {
        if (!hasNotificationPermission()) {
            pendingStartAfterOverlayGrant = true
            pendingAutoMangaAfterOverlayGrant = enableAutoManga
            requestNotificationPermission()
            return
        }
        if (enableAutoManga) {
            OverlayService.setAutoManga(this, true)
        } else {
            OverlayService.start(this)
        }
        refreshUi()
    }

    private fun openOverlaySettings() {
        val intent = Intent(
            Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
            Uri.parse("package:$packageName"),
        )
        overlayPermissionLauncher.launch(intent)
    }

    private fun hasNotificationPermission(): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return true
        return ContextCompat.checkSelfPermission(
            this,
            Manifest.permission.POST_NOTIFICATIONS,
        ) == PackageManager.PERMISSION_GRANTED
    }

    private fun requestNotificationPermission() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }

    private fun pasteApiKeyFromClipboard() {
        val preset = prefs.provider
        if (!preset.isAi) return

        val clipboard = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        val raw = clipboard.primaryClip
            ?.takeIf { it.itemCount > 0 }
            ?.getItemAt(0)
            ?.coerceToText(this)
            ?.toString()

        val cleaned = sanitizeClipboardApiKey(raw)
        if (cleaned == null) {
            Toast.makeText(this, getString(R.string.msg_key_invalid), Toast.LENGTH_SHORT).show()
            return
        }

        prefs.setApiKey(preset, cleaned)
        val masked = maskApiKey(cleaned)
        aiTestIsError = false
        aiTestMessage = null
        Toast.makeText(this, getString(R.string.msg_key_saved, masked), Toast.LENGTH_SHORT).show()
        refreshUi()
    }

    private fun refreshUi() {
        isUpdatingUi = true
        try {
            val running = OverlayServiceState.isRunning
            binding.switchMaster.isChecked = running
            binding.switchAutoManga.isChecked = OverlayServiceState.isAutoMangaEnabled

            // Pop-up-free Accessibility capture card (Android 11+ only)
            if (TlpackCaptureAccessibilityService.isSupported()) {
                binding.cardCaptureMode.visibility = View.VISIBLE
                val a11yActive = TlpackCaptureAccessibilityService.isConnected() ||
                    OverlayServiceState.isAccessibilityConnected
                if (a11yActive) {
                    binding.txtCaptureModeBadge.text = getString(R.string.capture_badge_nopopup)
                    binding.txtCaptureModeBadge.setBackgroundResource(R.drawable.bg_status_pill_active)
                    binding.txtCaptureModeBadge.setTextColor(
                        ContextCompat.getColor(this, R.color.status_active_text),
                    )
                    binding.txtCaptureModeDesc.text = getString(R.string.capture_desc_nopopup)
                    binding.rowCaptureActions.visibility = View.GONE
                } else {
                    binding.txtCaptureModeBadge.text = getString(R.string.capture_badge_standard)
                    binding.txtCaptureModeBadge.setBackgroundResource(R.drawable.bg_status_pill_idle)
                    binding.txtCaptureModeBadge.setTextColor(
                        ContextCompat.getColor(this, R.color.status_idle_text),
                    )
                    binding.txtCaptureModeDesc.text = getString(R.string.capture_desc_standard)
                    binding.rowCaptureActions.visibility = View.VISIBLE
                }
            } else {
                binding.cardCaptureMode.visibility = View.GONE
            }

            if (running) {
                binding.statusPill.setBackgroundResource(R.drawable.bg_status_pill_active)
                binding.statusDot.setBackgroundResource(R.drawable.dot_status_active)
                binding.statusLabel.text = getString(R.string.status_active)
                binding.statusLabel.setTextColor(
                    ContextCompat.getColor(this, R.color.status_active_text),
                )
            } else {
                binding.statusPill.setBackgroundResource(R.drawable.bg_status_pill_idle)
                binding.statusDot.setBackgroundResource(R.drawable.dot_status_idle)
                binding.statusLabel.text = getString(R.string.status_idle)
                binding.statusLabel.setTextColor(
                    ContextCompat.getColor(this, R.color.status_idle_text),
                )
            }

            // Friendly permission banner
            val hasOverlay = Settings.canDrawOverlays(this)
            val hasNotif = hasNotificationPermission()
            when {
                !hasOverlay -> {
                    binding.cardPermissionBanner.visibility = View.VISIBLE
                    binding.txtPermBannerDesc.text = getString(R.string.perm_banner_desc_overlay)
                    binding.btnGrantPermission.text = getString(R.string.perm_banner_action_overlay)
                }
                !hasNotif -> {
                    binding.cardPermissionBanner.visibility = View.VISIBLE
                    binding.txtPermBannerDesc.text = getString(R.string.perm_banner_desc_notif)
                    binding.btnGrantPermission.text = getString(R.string.perm_banner_action_notif)
                }
                else -> {
                    binding.cardPermissionBanner.visibility = View.GONE
                }
            }

            // Tone cards
            val tone = prefs.tone
            binding.optToneCasual.setBackgroundResource(
                if (tone == TranslationTone.CASUAL) {
                    R.drawable.bg_option_selected
                } else {
                    R.drawable.bg_option_unselected
                },
            )
            binding.optTonePolished.setBackgroundResource(
                if (tone == TranslationTone.POLISHED) {
                    R.drawable.bg_option_selected
                } else {
                    R.drawable.bg_option_unselected
                },
            )

            // Provider cards & AI key panel
            val provider = prefs.provider
            binding.optProviderInstant.setBackgroundResource(
                if (provider == AiProviderPreset.INSTANT) {
                    R.drawable.bg_option_selected
                } else {
                    R.drawable.bg_option_unselected
                },
            )
            binding.optProviderGroq.setBackgroundResource(
                if (provider == AiProviderPreset.GROQ) {
                    R.drawable.bg_option_selected
                } else {
                    R.drawable.bg_option_unselected
                },
            )
            binding.optProviderGemini.setBackgroundResource(
                if (provider == AiProviderPreset.GEMINI) {
                    R.drawable.bg_option_selected
                } else {
                    R.drawable.bg_option_unselected
                },
            )

            if (provider.isAi) {
                binding.panelAiKey.visibility = View.VISIBLE
                binding.txtAiPanelTitle.text = when (provider) {
                    AiProviderPreset.GROQ -> getString(R.string.ai_panel_title_groq)
                    AiProviderPreset.GEMINI -> getString(R.string.ai_panel_title_gemini)
                    AiProviderPreset.INSTANT -> ""
                }
                val savedKey = prefs.getApiKey(provider)
                binding.btnTestKey.isEnabled = !isTestingKey && savedKey.isNotEmpty()
                if (savedKey.isEmpty()) {
                    binding.txtAiKeyStatus.text = getString(R.string.ai_key_empty)
                    binding.txtAiKeyStatus.setTextColor(
                        ContextCompat.getColor(this, R.color.status_warn_text),
                    )
                    binding.btnClearKey.visibility = View.GONE
                } else {
                    val masked = maskApiKey(savedKey)
                    binding.txtAiKeyStatus.text = getString(R.string.ai_key_active, masked)
                    binding.txtAiKeyStatus.setTextColor(
                        ContextCompat.getColor(this, R.color.status_active_text),
                    )
                    binding.btnClearKey.visibility = View.VISIBLE
                }

                val testMsg = aiTestMessage
                if (testMsg.isNullOrBlank()) {
                    binding.txtAiTestStatus.visibility = View.GONE
                } else {
                    binding.txtAiTestStatus.visibility = View.VISIBLE
                    binding.txtAiTestStatus.text = testMsg
                    val colorRes = when {
                        isTestingKey -> R.color.accent_cyan
                        aiTestIsError -> R.color.danger_red
                        else -> R.color.status_active_text
                    }
                    binding.txtAiTestStatus.setTextColor(ContextCompat.getColor(this, colorRes))
                }
            } else {
                binding.panelAiKey.visibility = View.GONE
            }

            binding.btnClearCache.text =
                getString(R.string.btn_clear_cache, TranslationEngine.cacheSize())
        } finally {
            isUpdatingUi = false
        }
    }
}
