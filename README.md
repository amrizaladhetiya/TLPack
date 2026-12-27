<div align="center">

<img src="assets/logo.png" alt="TLPack Logo" width="136" height="136" />

# TLPack

**Real-time screen translator ringan untuk game, manga, dan artikel (Inggris → Indonesia)**  
**Windows (Pure Rust • ~2,3 MB • 0 MB VRAM) & Android (Kotlin + ML Kit • ~14,3 MB) • 100% Gratis**

[![Windows 10/11 x64](https://img.shields.io/badge/Windows-v1.1.0%20x64-0EA5E9?style=flat-square&logo=windows)](https://github.com/amrizaladhetiya/TLPack/releases/tag/v1.1.0)
[![Android 8+ APK](https://img.shields.io/badge/Android-v1.1.0%20APK-10B981?style=flat-square&logo=android)](https://github.com/amrizaladhetiya/TLPack/releases/tag/android-v1.1.0)
[![Pure Rust](https://img.shields.io/badge/Windows-Pure%20Rust%20%7C%200%20MB%20VRAM-F97316?style=flat-square&logo=rust)](#arsitektur--prinsip-desain)
[![License: MIT](https://img.shields.io/badge/License-MIT-64748B?style=flat-square)](LICENSE)

</div>

---

TLPack menerjemahkan teks Inggris di layar **Windows** maupun **Android** secara langsung ke Bahasa Indonesia yang luwes & natural — paham bahasa gaul (slang manga/internet) dan istilah RPG/game, tanpa Electron/WebView2, dan **100% gratis** (tanpa wajib API key).

<div align="center">
  <img src="assets/dashboard-preview.png" alt="TLPack Dark Mode Dashboard" width="460" />
</div>

---

## Unduh TLPack v1.1.0

### Windows (10 / 11 x64) — [Rilis Windows v1.1.0](https://github.com/amrizaladhetiya/TLPack/releases/tag/v1.1.0)

| Paket | Cocok Untuk | Keterangan |
| --- | --- | --- |
| **[`TLPack-Setup-v1.1.0.exe`](https://github.com/amrizaladhetiya/TLPack/releases/download/v1.1.0/TLPack-Setup-v1.1.0.exe)** *(Direkomendasikan)* | Pengguna umum | Installer Windows ringan tanpa perlu izin Admin (UAC). Terpasang di `%LocalAppData%\Programs\TLPack` dengan shortcut Start Menu & Desktop, serta **Auto-Updater 1-klik** di dalam Dashboard. Pengaturan & API key tersimpan aman di `%AppData%\TLPack`. |
| **[`TLPack-v1.1.0-portable.zip`](https://github.com/amrizaladhetiya/TLPack/releases/download/v1.1.0/TLPack-v1.1.0-portable.zip)** | Gamer & pengguna teknis | Tinggal ekstrak dan klik ganda `TLPack.exe` tanpa instalasi. Dilengkapi `portable.flag` dan mendukung **Auto-Updater mandiri** langsung menimpa `TLPack.exe`. |

> **Tentang Peringatan Biru Windows SmartScreen:**  
> Karena TLPack adalah aplikasi *open-source* tanpa sertifikat *Code Signing* berbayar, Windows mungkin memunculkan *"Windows protected your PC"* saat pertama kali dijalankan. Klik **More info → Run anyway**. Semua rilis resmi di-build transparan oleh **GitHub Actions** lengkap dengan `SHA256SUMS.txt`.

### Android (Android 8.0+ / API 26+) — [Rilis Android v1.1.0](https://github.com/amrizaladhetiya/TLPack/releases/tag/android-v1.1.0)

| Paket | Ukuran | Keterangan |
| --- | --- | --- |
| **[`TLPack-Android-v1.1.0-arm64.apk`](https://github.com/amrizaladhetiya/TLPack/releases/download/android-v1.1.0/TLPack-Android-v1.1.0-arm64.apk)** *(Direkomendasikan)* | **~14,3 MB** | Build R8 ramping (`-dontobfuscate`) bertanda tangan **Release Keystore permanen** untuk HP Android 64-bit (`arm64-v8a`), dilengkapi **In-App Auto-Updater** (update selanjutnya tinggal ketuk di dalam aplikasi tanpa uninstall!), OCR offline Google ML Kit, & **ramah Google Play Protect**. |
| **[`TLPack-Android-v1.1.0-universal.apk`](https://github.com/amrizaladhetiya/TLPack/releases/download/android-v1.1.0/TLPack-Android-v1.1.0-universal.apk)** | ~42,9 MB | Build universal untuk perangkat 32-bit lama atau emulator. |

---

## Fitur Utama (Windows & Android)

- **Super Ringan & Native:**
  - **Windows:** Pure Rust (~2,3 MB, 0 MB VRAM, < 15 MB idle RAM), render CPU `tiny-skia` + `cosmic-text`, overlay tembus klik Win32 *Layered Window*.
  - **Android:** Native Kotlin + Google ML Kit OCR offline (~14,3 MB APK `arm64-v8a`), Floating Bubble menempel tepi layar, dan ukuran font/kotak proporsional mengikuti besar teks asli yang di-scan.
- **Tiga Cara Scan Fleksibel:**
  - **Scan Layar Penuh:** `Alt + T` (Windows) atau **Ketuk 1× Floating Bubble** (Android).
  - **Auto Manga Mode:** `Alt + M` (Windows) atau **Sakelar Auto Manga / Menu Cepat Gelembung** (Android) — overlay tembus klik/sentuh; otomatis hilang saat scroll dan menerjemahkan halaman baru begitu layar diam, 0% CPU saat dimatikan.
  - **Scan Area / Region Select:** `Alt + R` / `Alt + Q` (Windows) atau **Tekan Tahan Gelembung → Scan Area** (Android) — seret kotak khusus area dialog game atau balon komik.
- **Ramah Google Play Protect (Tanpa Izin Berisiko):** Menggunakan `MediaProjection` resmi Android dengan default *Share entire screen* (izin cukup 1× per sesi) — tanpa `AccessibilityService`, tanpa akses SMS, dan tanpa membaca kata sandi aplikasi lain.
- **Terjemahan Luwes & Paham Slang/Istilah Game (100% Gratis):**
  - **Instan (Gratis, Tanpa API Key):** Siap pakai langsung dengan naturalizer idiom/slang & istilah RPG (`HP`, `Mana`, `Cooldown`, `Crit`, `Flask`, `Boss`, `Checkpoint`).
  - **AI Groq / AI Gemini (Gratis 1-Klik):** Cukup klik **Ambil Key Gratis** → salin key → **Tempel Key** → **Tes Key** langsung dari Dashboard.
  - Dua pilihan gaya bahasa: **Santai (Manga & Game)** dan **Rapi (Artikel)**.
- **In-App Auto-Updater (Windows & Android):** Cek pembaruan otomatis (~2 KB JSON via GitHub Releases API), verifikasi integritas SHA-256, dan pasang pembaruan langsung dari dalam Dashboard (1-klik untuk Installer/Portable Windows dan 1-tap timpa langsung untuk Android v1.1.0+).
- **Ramah Pemakaian Harian:**
  - **Auto-Skip Bahasa Indonesia:** Teks yang sudah berbahasa Indonesia dilewati otomatis agar tidak tertimpa kotak.
  - **Filter HUD & Status Bar:** Otomatis menyaring angka `FPS`, `MS`, `GPU`, `CPU`, `MEM`, jam & baterai status bar HP.
  - **Cache Lokal 0 ms:** Terjemahan yang sudah muncul disimpan di memori sesi berjalan.

---

## Panduan 30 Detik

### Di Windows
1. Jalankan **TLPack** lalu buka game (**wajib mode Borderless Windowed**, bukan *Exclusive Fullscreen*), manga, atau artikel.
2. Gunakan pintasan:

| Pintasan / Aksi | Fungsi |
| --- | --- |
| `Alt + T` | Scan & terjemahkan seluruh layar aktif |
| **Klik kiri / kanan di luar kotak** | Tutup overlay manual seketika (klik tetap tembus ke game/aplikasi) |
| `Esc` atau `Alt + T` | Tutup overlay manual lewat keyboard |
| `Alt + M` | Nyalakan / matikan **Auto Manga Mode** |
| `Alt + R` *(fallback `Alt + Q`)* | Pilih area layar tertentu (**Region Select**) |

### Di Android
1. Buka **TLPack**, beri izin **Tampil di atas aplikasi lain** & **Notifikasi**, lalu nyalakan **Floating Bubble**.
2. Ketuk gelembung sekali, pilih **Start / Next** pada dialog *Share entire screen* (cukup sekali per sesi), lalu gunakan gestur cepat di atas game/manga/PDF:

| Gestur | Fungsi |
| --- | --- |
| **Ketuk 1× Gelembung** | Scan & terjemahkan layar penuh (atau hentikan Auto Manga Mode jika aktif) |
| **Tekan Tahan Gelembung** | Buka **Menu Cepat** (`Scan Area`, `Auto Manga ON/OFF`, `Dashboard`, `Matikan`) |
| **Ketuk di luar kotak / ikon `X`** | Tutup overlay terjemahan manual |
| **Seret Gelembung ke `X` bawah tengah** | Tutup cepat TLPack (otomatis menyesuaikan tengah-bawah saat Portrait & game Landscape) |
| **Seret Gelembung ke tepi layar** | Pindah posisi (otomatis menempel ke tepi kiri/kanan) |

---

## Arsitektur & Prinsip Desain

```text
TLPack/
├── crates/core/           # Otak inti Rust (grouping teks, slang/game naturalizer, cache, Auto Manga diff)
├── apps/
│   ├── win-overlay/       # Aplikasi Windows native (Win32, Windows OCR, WinHTTP, tiny-skia, cosmic-text)
│   └── android/           # Aplikasi Android native (Kotlin, ML Kit OCR, Floating Bubble, Auto Manga, Region Select)
├── installer/             # Skrip Inno Setup 6 (tlpack.iss), ikon multi-resolusi (tlpack.ico), & package.ps1
├── assets/                # Master logo SVG/PNG & preview Dashboard
├── .github/workflows/     # CI & Auto-Release Windows + Android R8 APK via GitHub Actions
├── config.example.json    # Contoh struktur konfigurasi Windows
└── LICENSE                # MIT License
```

### Build Sendiri dari Source

**Windows (Rust 1.92+):**
```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release --workspace
.\installer\package.ps1 -Version "1.0.0"
```

**Android (JDK 17 + Android SDK 35):**
```bash
cd apps/android
gradle testDebugUnitTest assembleRelease
```

### Roadmap
- [x] **v1.0.0 Windows & Android:** Real-time EN → ID, Dark Mode Dashboard, Auto Manga Mode, Region Select, 1-Klik AI Groq/Gemini Gratis, Geser-ke-`X` tutup cepat, font proporsional, Installer + Portable & slim R8 APK.
- [x] **v1.1.0 Cross-Platform Auto-Updater:** In-app auto-update dengan verifikasi SHA-256 untuk Windows (Installer & Portable) dan Android (dengan Release Keystore permanen untuk update timpa tanpa uninstall).
- [ ] **v1.2.0:** Dukungan multi-bahasa sumber tambahan (JP / ZH / KR) opsional yang terisolasi bersih.

---

## Lisensi

Dirilis di bawah lisensi **[MIT License](LICENSE)** — bebas digunakan, dimodifikasi, dan dibagikan.
