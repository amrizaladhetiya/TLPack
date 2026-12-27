package com.amrizaladhetiya.tlpack

import com.amrizaladhetiya.tlpack.core.SemVer
import com.amrizaladhetiya.tlpack.core.UpdateParser
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class UpdateParserTest {

    @Test
    fun parsesAndOrdersAndroidSemVerTags() {
        val v102 = SemVer.parse("android-v1.0.2")
        val v110 = SemVer.parse("1.1.0")
        val v120 = SemVer.parse("android-v1.2.0-rc1")
        assertNotNull(v102)
        assertNotNull(v110)
        assertNotNull(v120)
        assertTrue(v102!! < v110!!)
        assertTrue(v110 < v120!!)
        assertEquals("1.1.0", v110.displayString())
        assertNull(SemVer.parse("not-a-version"))
    }

    @Test
    fun selectsNewestAndroidReleaseIgnoringWindowsAndPrereleases() {
        val json = """
            [
              {
                "tag_name": "v2.0.0",
                "draft": false,
                "prerelease": false,
                "html_url": "https://github.com/amrizaladhetiya/TLPack/releases/tag/v2.0.0",
                "body": "Windows release only",
                "assets": [
                  { "name": "TLPack-Setup-v2.0.0.exe", "browser_download_url": "https://github.com/a/win.exe", "size": 3100000 }
                ]
              },
              {
                "tag_name": "android-v1.3.0-beta",
                "draft": false,
                "prerelease": true,
                "html_url": "https://github.com/amrizaladhetiya/TLPack/releases/tag/android-v1.3.0-beta",
                "body": "Pre-release",
                "assets": [
                  { "name": "TLPack-Android-v1.3.0-arm64.apk", "browser_download_url": "https://github.com/a/beta.apk", "size": 15000000 }
                ]
              },
              {
                "tag_name": "android-v1.1.0",
                "draft": false,
                "prerelease": false,
                "html_url": "https://github.com/amrizaladhetiya/TLPack/releases/tag/android-v1.1.0",
                "body": "## TLPack Android v1.1.0\n- **Auto-Updater:** Cek dan pasang update langsung di dalam aplikasi.",
                "assets": [
                  { "name": "TLPack-Android-v1.1.0-arm64.apk", "browser_download_url": "https://github.com/amrizaladhetiya/TLPack/releases/download/android-v1.1.0/TLPack-Android-v1.1.0-arm64.apk", "size": 15000000 },
                  { "name": "TLPack-Android-v1.1.0-universal.apk", "browser_download_url": "https://github.com/amrizaladhetiya/TLPack/releases/download/android-v1.1.0/TLPack-Android-v1.1.0-universal.apk", "size": 45000000 },
                  { "name": "SHA256SUMS-Android.txt", "browser_download_url": "https://github.com/amrizaladhetiya/TLPack/releases/download/android-v1.1.0/SHA256SUMS-Android.txt", "size": 200 }
                ]
              }
            ]
        """.trimIndent()

        val arm64 = UpdateParser.parseLatestAndroidRelease(json, "1.0.2", preferArm64 = true)
        assertNotNull(arm64)
        assertEquals("android-v1.1.0", arm64!!.tagName)
        assertEquals("TLPack-Android-v1.1.0-arm64.apk", arm64.assetName)
        assertNotNull(arm64.checksumsUrl)
        assertTrue(arm64.notesSummary.contains("Auto-Updater"))

        val uni = UpdateParser.parseLatestAndroidRelease(json, "1.0.2", preferArm64 = false)
        assertNotNull(uni)
        assertEquals("TLPack-Android-v1.1.0-universal.apk", uni!!.assetName)

        // Already on 1.1.0 -> null
        assertNull(UpdateParser.parseLatestAndroidRelease(json, "1.1.0", preferArm64 = true))
    }

    @Test
    fun parsesSha256SumsCaseInsensitively() {
        val sums = """
            9DBFD869C314CC23F59D60E705C5E4AA9E0AE1647A476F12885F5E74A6C4CEC9  TLPack-Android-v1.1.0-arm64.apk
            5FE267689327E69CB16A2108E493256A0CF9E420AADC5F742EBC9D6F6E9626E9  TLPack-Android-v1.1.0-universal.apk
        """.trimIndent()

        assertEquals(
            "9dbfd869c314cc23f59d60e705c5e4aa9e0ae1647a476f12885f5e74a6c4cec9",
            UpdateParser.parseSha256ForAsset(sums, "TLPack-Android-v1.1.0-arm64.apk"),
        )
        assertNull(UpdateParser.parseSha256ForAsset(sums, "missing.apk"))
    }
}
