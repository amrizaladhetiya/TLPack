use serde_json::Value;

/// Parsed Semantic Version (`major.minor.patch`) supporting tags like `v1.1.0`, `1.1.0`, or
/// `android-v1.1.0-beta`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl SemVer {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let after_prefix = trimmed
            .strip_prefix("android-v")
            .or_else(|| trimmed.strip_prefix("android-"))
            .or_else(|| trimmed.strip_prefix('v'))
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);

        let core = after_prefix
            .split(['-', '+'])
            .next()
            .unwrap_or("")
            .trim();

        let mut parts = core.split('.');
        let major = parts.next()?.parse::<u32>().ok()?;
        let minor = parts.next()?.parse::<u32>().ok()?;
        let patch = parts
            .next()
            .map(|p| p.parse::<u32>().ok())
            .unwrap_or(Some(0))?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
        })
    }

    pub fn display_string(self) -> String {
        format!("{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Distribution package kind for Windows self-updating.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowsDistKind {
    Installer,
    Portable,
}

/// Metadata for a newer TLPack release discovered from GitHub Releases API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub version: SemVer,
    pub html_url: String,
    pub notes_summary: String,
    pub asset_name: String,
    pub download_url: String,
    pub asset_size_bytes: u64,
    pub checksums_url: Option<String>,
}

impl ReleaseInfo {
    pub fn size_mb_label(&self) -> String {
        if self.asset_size_bytes == 0 {
            return String::new();
        }
        let mb = (self.asset_size_bytes as f64) / (1024.0 * 1024.0);
        format!("{mb:.1} MB")
    }
}

/// Parses the JSON array returned by `GET /repos/{owner}/{repo}/releases` and returns the newest
/// stable Windows release (`vX.Y.Z`) strictly newer than `current_version`.
pub fn parse_latest_windows_release(
    releases_json: &str,
    current_version: &str,
    dist_kind: WindowsDistKind,
) -> Result<Option<ReleaseInfo>, String> {
    let current = SemVer::parse(current_version)
        .ok_or_else(|| format!("invalid current version: '{current_version}'"))?;

    let root: Value =
        serde_json::from_str(releases_json).map_err(|e| format!("invalid releases JSON: {e}"))?;
    let Some(items) = root.as_array() else {
        return Err("expected JSON array from GitHub Releases API".to_string());
    };

    let mut best: Option<ReleaseInfo> = None;

    for rel in items {
        if rel.get("draft").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        if rel
            .get("prerelease")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            continue;
        }

        let Some(tag) = rel.get("tag_name").and_then(Value::as_str) else {
            continue;
        };
        // Only consider Windows tags (`v1.1.0`), ignoring `android-v*` tags in the same monorepo.
        if !is_windows_release_tag(tag) {
            continue;
        }
        let Some(ver) = SemVer::parse(tag) else {
            continue;
        };
        if ver <= current {
            continue;
        }

        let Some(assets) = rel.get("assets").and_then(Value::as_array) else {
            continue;
        };
        let Some((asset_name, download_url, asset_size_bytes)) =
            select_windows_asset(assets, dist_kind)
        else {
            continue;
        };

        let checksums_url = assets.iter().find_map(|a| {
            let name = a.get("name").and_then(Value::as_str)?;
            if name.eq_ignore_ascii_case("SHA256SUMS.txt") {
                a.get("browser_download_url")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            } else {
                None
            }
        });

        let html_url = rel
            .get("html_url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let body = rel.get("body").and_then(Value::as_str).unwrap_or("");
        let notes_summary = summarize_release_body(body);

        let candidate = ReleaseInfo {
            tag_name: tag.to_string(),
            version: ver,
            html_url,
            notes_summary,
            asset_name,
            download_url,
            asset_size_bytes,
            checksums_url,
        };

        if best.as_ref().is_none_or(|b| candidate.version > b.version) {
            best = Some(candidate);
        }
    }

    Ok(best)
}

fn is_windows_release_tag(tag: &str) -> bool {
    let trimmed = tag.trim();
    let Some(rest) = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
    else {
        return false;
    };
    rest.bytes().next().is_some_and(|b| b.is_ascii_digit())
}

fn select_windows_asset(
    assets: &[Value],
    dist_kind: WindowsDistKind,
) -> Option<(String, String, u64)> {
    let matcher = |name: &str, want_installer: bool| -> bool {
        let lower = name.to_ascii_lowercase();
        if want_installer {
            lower.starts_with("tlpack-setup-") && lower.ends_with(".exe")
        } else {
            lower.starts_with("tlpack-") && lower.ends_with("-portable.zip")
        }
    };

    let want_installer = dist_kind == WindowsDistKind::Installer;
    // Prefer matching distribution kind; fall back to installer if portable zip isn't present.
    let order = if want_installer {
        [true, false]
    } else {
        [false, true]
    };

    for try_installer in order {
        for asset in assets {
            let Some(name) = asset.get("name").and_then(Value::as_str) else {
                continue;
            };
            if !matcher(name, try_installer) {
                continue;
            }
            let Some(url) = asset
                .get("browser_download_url")
                .and_then(Value::as_str)
                .filter(|u| u.starts_with("https://"))
            else {
                continue;
            };
            let size = asset.get("size").and_then(Value::as_u64).unwrap_or(0);
            return Some((name.to_string(), url.to_string(), size));
        }
    }

    None
}

fn summarize_release_body(body: &str) -> String {
    for raw_line in body.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with('>')
            || trimmed.starts_with("```")
        {
            continue;
        }
        let cleaned = trimmed
            .trim_start_matches(['-', '*', '•', ' '])
            .replace("**", "")
            .replace('`', "");
        let compact: String = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
        if compact.len() >= 8 {
            let truncated: String = compact.chars().take(96).collect();
            return truncated;
        }
    }
    "Pembaruan & perbaikan terbaru TLPack tersedia.".to_string()
}

/// Extracts the expected 64-character lowercase SHA-256 hex digest for `asset_name` from a standard
/// `SHA256SUMS.txt` file (`<hash>  <filename>`).
pub fn parse_sha256_for_asset(sums_text: &str, asset_name: &str) -> Option<String> {
    let target = asset_name.trim().to_ascii_lowercase();
    for line in sums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(file) = parts.next() else {
            continue;
        };
        let file_clean = file.trim_start_matches('*').to_ascii_lowercase();
        if file_clean == target && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Minimal zero-dependency pure-Rust SHA-256 (FIPS 180-4) returning a 64-char lowercase hex string.
/// Used to verify downloaded Windows update packages against `SHA256SUMS.txt` before execution.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    for chunk in padded.as_chunks::<64>().0 {
        for (i, slot) in w.iter_mut().enumerate().take(16) {
            let o = i * 4;
            *slot = u32::from_be_bytes([chunk[o], chunk[o + 1], chunk[o + 2], chunk[o + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;

        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = String::with_capacity(64);
    for word in h {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{word:08x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_orders_semver_tags() {
        let v100 = SemVer::parse("v1.0.0").unwrap();
        let v110 = SemVer::parse("1.1.0").unwrap();
        let v111 = SemVer::parse("android-v1.1.1-beta").unwrap();
        assert!(v100 < v110);
        assert!(v110 < v111);
        assert_eq!(v110.display_string(), "1.1.0");
        assert_eq!(SemVer::parse("not-a-version"), None);
    }

    #[test]
    fn selects_newest_windows_release_and_ignores_android_and_prereleases() {
        let json = r###"[
            {
                "tag_name": "android-v1.2.0",
                "draft": false,
                "prerelease": false,
                "html_url": "https://github.com/amrizaladhetiya/TLPack/releases/tag/android-v1.2.0",
                "body": "Android release",
                "assets": [
                    { "name": "TLPack-Android-v1.2.0-arm64.apk", "browser_download_url": "https://github.com/a/b.apk", "size": 15000000 }
                ]
            },
            {
                "tag_name": "v1.3.0-rc1",
                "draft": false,
                "prerelease": true,
                "html_url": "https://github.com/amrizaladhetiya/TLPack/releases/tag/v1.3.0-rc1",
                "body": "RC",
                "assets": [
                    { "name": "TLPack-Setup-v1.3.0-rc1.exe", "browser_download_url": "https://github.com/a/rc.exe", "size": 2500000 }
                ]
            },
            {
                "tag_name": "v1.1.0",
                "draft": false,
                "prerelease": false,
                "html_url": "https://github.com/amrizaladhetiya/TLPack/releases/tag/v1.1.0",
                "body": "## TLPack v1.1.0\n- **Auto-Updater:** Update 1-klik langsung dari Dashboard.",
                "assets": [
                    { "name": "TLPack-Setup-v1.1.0.exe", "browser_download_url": "https://github.com/amrizaladhetiya/TLPack/releases/download/v1.1.0/TLPack-Setup-v1.1.0.exe", "size": 2621440 },
                    { "name": "TLPack-v1.1.0-portable.zip", "browser_download_url": "https://github.com/amrizaladhetiya/TLPack/releases/download/v1.1.0/TLPack-v1.1.0-portable.zip", "size": 2411724 },
                    { "name": "SHA256SUMS.txt", "browser_download_url": "https://github.com/amrizaladhetiya/TLPack/releases/download/v1.1.0/SHA256SUMS.txt", "size": 180 }
                ]
            }
        ]"###;

        let inst = parse_latest_windows_release(json, "1.0.0", WindowsDistKind::Installer)
            .unwrap()
            .expect("should find v1.1.0 installer");
        assert_eq!(inst.tag_name, "v1.1.0");
        assert_eq!(inst.asset_name, "TLPack-Setup-v1.1.0.exe");
        assert_eq!(inst.size_mb_label(), "2.5 MB");
        assert!(inst.checksums_url.is_some());
        assert!(inst.notes_summary.contains("Auto-Updater"));

        let port = parse_latest_windows_release(json, "1.0.0", WindowsDistKind::Portable)
            .unwrap()
            .expect("should find v1.1.0 portable zip");
        assert_eq!(port.asset_name, "TLPack-v1.1.0-portable.zip");

        // Already up to date -> None
        assert_eq!(
            parse_latest_windows_release(json, "1.1.0", WindowsDistKind::Installer).unwrap(),
            None
        );
    }

    #[test]
    fn sha256_matches_nist_vectors_and_parses_checksums_file() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );

        let sums = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD  TLPack-Setup-v1.1.0.exe\n";
        assert_eq!(
            parse_sha256_for_asset(sums, "TLPack-Setup-v1.1.0.exe").as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
    }
}
