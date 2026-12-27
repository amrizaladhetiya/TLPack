package com.amrizaladhetiya.tlpack.capture

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.media.projection.MediaProjectionConfig
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Bundle
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import com.amrizaladhetiya.tlpack.R
import com.amrizaladhetiya.tlpack.service.OverlayService

/**
 * Lightweight transparent Activity used to request Android's `MediaProjection` screen capture
 * consent once per session and immediately forward the token to [OverlayService].
 */
class ProjectionConsentActivity : AppCompatActivity() {
    private var postGrantAction: String = ACTION_SCAN_FULL

    private val consentLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult(),
    ) { result ->
        val data = result.data
        if (result.resultCode == Activity.RESULT_OK && data != null) {
            OverlayService.notifyProjectionGranted(
                context = this,
                resultCode = result.resultCode,
                data = data,
                postGrantAction = postGrantAction,
            )
        } else {
            OverlayService.notifyProjectionDenied(this)
            Toast.makeText(this, getString(R.string.msg_projection_denied), Toast.LENGTH_SHORT)
                .show()
        }
        finish()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        postGrantAction = intent.getStringExtra(EXTRA_POST_GRANT_ACTION) ?: ACTION_SCAN_FULL

        if (savedInstanceState == null) {
            val mgr = getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
            val captureIntent = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                mgr.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay())
            } else {
                mgr.createScreenCaptureIntent()
            }
            consentLauncher.launch(captureIntent)
        }
    }

    companion object {
        private const val EXTRA_POST_GRANT_ACTION = "extra_post_grant_action"

        const val ACTION_SCAN_FULL = "scan_full"
        const val ACTION_REGION_SELECT = "region_select"
        const val ACTION_AUTO_MANGA = "auto_manga"
        const val ACTION_NONE = "none"

        fun launch(context: Context, postGrantAction: String = ACTION_SCAN_FULL) {
            val intent = Intent(context, ProjectionConsentActivity::class.java).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION)
                putExtra(EXTRA_POST_GRANT_ACTION, postGrantAction)
            }
            context.startActivity(intent)
        }
    }
}
