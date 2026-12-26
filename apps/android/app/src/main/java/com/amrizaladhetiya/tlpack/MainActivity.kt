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
import com.amrizaladhetiya.tlpack.data.TlpackPrefs
import com.amrizaladhetiya.tlpack.databinding.ActivityMainBinding
import com.amrizaladhetiya.tlpack.model.AiProviderPreset
import com.amrizaladhetiya.tlpack.model.TranslationTone
import com.amrizaladhetiya.tlpack.model.maskApiKey
import com.amrizaladhetiya.tlpack.model.sanitizeClipboardApiKey
import com.amrizaladhetiya.tlpack.service.OverlayService
import com.amrizaladhetiya.tlpack.service.OverlayServiceState

/**
 * Dark Mode Dashboard matching TLPack Windows v1.0.
 * Manages overlay/notification permissions, Floating Bubble toggle, tone, and free AI presets.
 */
class MainActivity : AppCompatActivity() {
    private lateinit var binding: ActivityMainBinding
    private lateinit var prefs: TlpackPrefs

    private var isUpdatingUi = false
    private var pendingStartAfterOverlayGrant = false

    private val overlayPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult(),
    ) {
        val granted = Settings.canDrawOverlays(this)
        refreshUi()
        if (granted && pendingStartAfterOverlayGrant) {
            pendingStartAfterOverlayGrant = false
            startBubbleWithNotificationCheck()
        } else {
            pendingStartAfterOverlayGrant = false
        }
    }

    private val notificationPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) {
        refreshUi()
        if (pendingStartAfterOverlayGrant && Settings.canDrawOverlays(this)) {
            pendingStartAfterOverlayGrant = false
            OverlayService.start(this)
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
                    startBubbleWithNotificationCheck()
                }
            } else {
                OverlayService.stop(this)
                refreshUi()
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
            refreshUi()
        }
        binding.optProviderGroq.setOnClickListener {
            prefs.provider = AiProviderPreset.GROQ
            refreshUi()
        }
        binding.optProviderGemini.setOnClickListener {
            prefs.provider = AiProviderPreset.GEMINI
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

        binding.btnClearKey.setOnClickListener {
            val preset = prefs.provider
            if (preset.isAi) {
                prefs.setApiKey(preset, "")
                Toast.makeText(this, getString(R.string.msg_key_cleared), Toast.LENGTH_SHORT).show()
                refreshUi()
            }
        }
    }

    private fun startBubbleWithNotificationCheck() {
        if (!hasNotificationPermission()) {
            pendingStartAfterOverlayGrant = true
            requestNotificationPermission()
            return
        }
        OverlayService.start(this)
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
        Toast.makeText(this, getString(R.string.msg_key_saved, masked), Toast.LENGTH_SHORT).show()
        refreshUi()
    }

    private fun refreshUi() {
        isUpdatingUi = true
        try {
            val running = OverlayServiceState.isRunning
            binding.switchMaster.isChecked = running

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
            } else {
                binding.panelAiKey.visibility = View.GONE
            }
        } finally {
            isUpdatingUi = false
        }
    }
}
