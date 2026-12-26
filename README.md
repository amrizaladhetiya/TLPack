<div align="center">

<img src="assets/logo.png" alt="TLPack Logo" width="136" height="136" />

# TLPack

**Real-time screen translator ringan untuk game, manga, dan artikel (Inggris → Indonesia)**  
**Pure Rust • ~2,3 MB • 0 MB VRAM • < 15 MB Idle RAM • 100% Gratis**

[![Windows 10/11 x64](https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0EA5E9?style=flat-square&logo=windows)](https://github.com/amrizaladhetiya/TLPack/releases/latest)
[![Pure Rust](https://img.shields.io/badge/Pure%20Rust-0%20MB%20VRAM-F97316?style=flat-square&logo=rust)](#arsitektur--prinsip-desain)
[![License: MIT](https://img.shields.io/badge/License-MIT-10B981?style=flat-square)](LICENSE)

</div>

---

TLPack menerjemahkan teks Inggris di layar Windows secara langsung ke Bahasa Indonesia yang luwes & natural — tanpa Electron, tanpa WebView2, tanpa memakan VRAM GPU, dan tetap tembus klik di atas game (*Borderless Windowed*), browser manga, maupun artikel.

<div align="center">
  <img src="assets/dashboard-preview.png" alt="TLPack Dark Mode Dashboard" width="460" />
</div>

---

## Unduh TLPack v1.0.0 (Windows x64)

Buka halaman **[GitHub Releases](https://github.com/amrizaladhetiya/TLPack/releases/latest)** dan pilih salah satu paket:

| Paket | Cocok Untuk | Keterangan |
| --- | --- | --- |
| **`TLPack-Setup-v1.0.0.exe`** *(Direkomendasikan)* | Pengguna umum | Installer Windows ringan tanpa perlu izin Admin (UAC). Terpasang di `%LocalAppData%\Programs\TLPack` dengan shortcut Start Menu & Desktop. Pengaturan & API key tersimpan aman di `%AppData%\TLPack` saat update. |
| **`TLPack-v1.0.0-portable.zip`** | Gamer & pengguna teknis | Tinggal ekstrak dan klik ganda `TLPack.exe` tanpa instalasi. Dilengkapi `portable.flag` agar `config.json` & log disimpan di folder yang sama. |

> **Tentang Peringatan Biru Windows SmartScreen:**  
> Karena TLPack adalah aplikasi *open-source* baru tanpa sertifikat *Code Signing* berbayar, Windows mungkin memunculkan pesan *"Windows protected your PC"* saat pertama kali dijalankan. Klik **More info → Run anyway**. Semua rilis resmi di-build secara transparan langsung oleh **GitHub Actions** beserta file verifikasi **`SHA256SUMS.txt`**.

---

## Fitur Utama

- **Super Ringan (Pure Rust, 0 MB VRAM):** Render overlay & Dashboard 100% di CPU (`tiny-skia` + `cosmic-text`) dengan jendela Win32 *Layered Window* (`UpdateLayeredWindow`) yang tembus klik dan tidak mencuri fokus game.
- **Tiga Cara Scan Fleksibel:**
  - **Manual (`Alt + T`)**: Terjemahkan layar aktif seketika. Tutup cukup dengan **klik kiri/kanan di area kosong luar kotak**, `Esc`, atau `Alt + T`.
  - **Auto Manga Mode (`Alt + M`)**: Memantau layar secara cerdas; otomatis menghapus overlay lama saat scroll dan menerjemahkan halaman baru begitu layar diam (~0,5 detik), serta 0% CPU saat dimatikan.
  - **Scan Area Game (`Alt + R` / `Alt + Q`)**: Seret kotak di area dialog tertentu saja.
- **Terjemahan Luwes & Paham Slang/Istilah Game:**
  - **Instan (Gratis, Tanpa API Key):** Siap pakai langsung lengkap dengan naturalizer idiom/slang & istilah RPG (`HP`, `Mana`, `Cooldown`, `Crit`, `Flask`, `Boss`, `Checkpoint`).
  - **AI Groq / AI Gemini (Gratis 1-Klik):** Untuk nuansa dialog manga & sarkasme paling manusiawi, cukup klik **Ambil Key Gratis** → salin key → **Tempel API Key** → **Tes Key** langsung dari Dashboard.
  - Dua pilihan gaya bahasa: **Santai (Manga & Game)** dan **Rapi (Artikel)**.
- **Ramah Pemakaian Harian:**
  - **Auto-Skip Bahasa Indonesia:** Teks yang sudah berbahasa Indonesia dilewati otomatis agar tidak tertimpa kotak.
  - **Filter HUD Hardware:** Otomatis menyaring angka `FPS`, `MS`, `GPU`, `CPU`, `MEM`, `MHz`, `W` agar tidak memenuhi layar game.
  - **Anti-Ghost & Screenshot-Friendly:** Overlay otomatis hilang saat `Alt+Tab` ke jendela lain, tetapi **tetap tampil 100% saat mengambil screenshot** (`Win+Shift+S`, `PrintScreen`, Snipping Tool, OBS).
  - **Cache Lokal 0 ms:** Hingga 2.000 entri terjemahan tersimpan di memori selama sesi berjalan.

---

## Panduan 30 Detik

1. Jalankan **TLPack** (klik ikon di Desktop / Start Menu, atau klik kiri ikon **TL** di System Tray).
2. Buka game (**wajib mode Borderless Windowed**, bukan *Exclusive Fullscreen*), manga, atau artikel berbahasa Inggris.
3. Gunakan pintasan berikut:

| Pintasan / Aksi | Fungsi |
| --- | --- |
| `Alt + T` | Scan & tampilkan terjemahan seluruh layar aktif |
| **Klik kiri / kanan di luar kotak** | Tutup overlay manual seketika (klik tetap tembus ke game/aplikasi) |
| `Esc` atau `Alt + T` | Tutup overlay manual lewat keyboard |
| `Alt + M` | Nyalakan / matikan **Auto Manga Mode** |
| `Alt + R` *(fallback `Alt + Q`)* | Pilih area layar tertentu (**Region Select**) |
| Klik tombol `X` di Dashboard | Sembunyikan ke System Tray (bebaskan memori UI) |

---

## Arsitektur & Roadmap

Repositori ini menggunakan arsitektur monorepo agar logika inti di `crates/core` dapat dipakai ulang untuk versi **Android** pada tahap berikutnya:

```text
TLPack/
├── crates/core/           # Logika bersama (grouping teks, slang/game naturalizer, LRU cache, Auto Manga diff)
├── apps/
│   └── win-overlay/       # Aplikasi Windows native (Win32, Windows Native OCR, WinHTTP, tiny-skia, cosmic-text)
├── installer/             # Skrip Inno Setup 6 (tlpack.iss), ikon multi-resolusi (tlpack.ico), & package.ps1
├── assets/                # Master logo SVG/PNG & preview Dashboard
├── .github/workflows/     # CI otomatis & auto-release installer Windows via GitHub Actions
├── config.example.json    # Contoh struktur konfigurasi
└── LICENSE                # MIT License
```

### Build Sendiri dari Source (Windows)

Prasyarat: **Rust 1.92+** (toolchain `x86_64-pc-windows-msvc` atau `x86_64-pc-windows-gnu` + Windows 10/11 dengan paket OCR `en-US`).

```powershell
# Jalankan unit test & clippy
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# Build binary release (~2,3 MB, ikon & metadata tertanam otomatis)
cargo build --release --workspace

# (Opsional) Kemas Installer Inno Setup + Portable ZIP ke folder dist/
.\installer\package.ps1 -Version "1.0.0"
```

### Roadmap
- [x] **v1.0.0 Windows:** Real-time EN → ID, Dark Mode Dashboard, Auto Manga Mode, Region Select, 1-Klik AI Groq/Gemini Gratis, Screenshot-friendly, Click-outside dismiss, Installer + Portable.
- [ ] **v1.1.0:** Dukungan multi-bahasa sumber tambahan (JP / ZH / KR) opsional yang terisolasi bersih.
- [ ] **Android App (`apps/android`):** Overlay *Accessibility / MediaProjection* dengan Google ML Kit + `crates/core` via UniFFI/JNI.

---

## Lisensi

Dirilis di bawah lisensi **[MIT License](LICENSE)** — bebas digunakan, dimodifikasi, dan dibagikan.
