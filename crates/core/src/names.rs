//! Names coming from the other device are untrusted. The result is always one plain file name.

use unicode_normalization::UnicodeNormalization;

const RESERVED: &[&str] = &["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "CLOCK$"];
const DANGEROUS: &[&str] = &[
    "exe",
    "msi",
    "msp",
    "mst",
    "msix",
    "msixbundle",
    "appx",
    "appxbundle",
    "appinstaller",
    "bat",
    "cmd",
    "com",
    "scr",
    "pif",
    "cpl",
    "ps1",
    "ps1xml",
    "psm1",
    "psd1",
    "psc1",
    "vbs",
    "vbe",
    "vb",
    "js",
    "jse",
    "mjs",
    "ws",
    "wsf",
    "wsc",
    "wsh",
    "sct",
    "hta",
    "lnk",
    "url",
    "scf",
    "reg",
    "inf",
    "ins",
    "isp",
    "dll",
    "sys",
    "drv",
    "ocx",
    "ax",
    "jar",
    "jnlp",
    "application",
    "gadget",
    "chm",
    "hlp",
    "msc",
    "job",
    "library-ms",
    "search-ms",
    "settingcontent-ms",
    "iso",
    "img",
    "vhd",
    "vhdx",
    "xll",
    "xlam",
    "docm",
    "xlsm",
    "pptm",
    "dotm",
    "xltm",
    "ppam",
    "py",
    "pyw",
    "pyz",
    "rb",
    "pl",
    "sh",
    "diagcab",
    "desktop",
    "theme",
    "themepack",
    "rdp",
    "one",
    "appref-ms",
    "website",
    "xlsb",
    "xla",
    "ppsm",
    "potm",
    "sldm",
    "iqy",
    "slk",
    "html",
    "htm",
    "xhtml",
    "mht",
    "mhtml",
    "svg",
];

/// Invisible or direction-changing characters used to disguise a name.
fn is_deceptive(c: char) -> bool {
    matches!(c, '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{061C}' | '\u{00AD}')
}

/// Turns any string into a safe single Windows file name, keeping Vietnamese, Japanese and emoji.
pub fn sanitize(raw: &str) -> String {
    let mut s: String = raw
        .nfc()
        .filter(|c| !is_deceptive(*c))
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    s.truncate(s.trim_end_matches(['.', ' ']).len());
    let s = s.trim_start();
    // Windows ignores everything after the first dot (and trailing spaces) when matching device names.
    let stem = s.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let numbered = |p: &str| {
        stem.strip_prefix(p).is_some_and(|r| {
            let mut it = r.chars();
            matches!(
                (it.next(), it.next()),
                (Some('0'..='9' | '¹' | '²' | '³'), None)
            )
        })
    };
    let s = if s.is_empty() {
        "file".to_string()
    } else if RESERVED.contains(&stem.as_str()) || numbered("COM") || numbered("LPT") {
        format!("_{s}")
    } else {
        s.to_string()
    };
    shorten(&s, 200)
}

/// Limits UTF-16 length while keeping the extension. Leaves room for " (123)".
fn shorten(s: &str, max: usize) -> String {
    let len = |s: &str| s.encode_utf16().count();
    if len(s) <= max {
        return s.to_string();
    }
    let (stem, ext) = split_ext(s);
    let ext = if len(ext) > 20 { "" } else { ext };
    let mut out = String::new();
    for c in stem.chars() {
        if len(&out) + c.len_utf16() + len(ext) > max {
            break;
        }
        out.push(c);
    }
    format!("{}{ext}", out.trim_end_matches(['.', ' ']))
}

/// Splits before the last dot; the extension part keeps its dot.
pub fn split_ext(s: &str) -> (&str, &str) {
    match s.rfind('.') {
        Some(i) if i > 0 => s.split_at(i),
        _ => (s, ""),
    }
}

/// `name (n).ext`; n = 0 is the name itself.
pub fn numbered(name: &str, n: u32) -> String {
    let (stem, ext) = split_ext(name);
    if n == 0 {
        name.to_string()
    } else {
        format!("{stem} ({n}){ext}")
    }
}

/// Needs a separate confirmation: Windows could run it, or the name hides what it is.
/// An extension is only a warning sign, its absence proves nothing.
pub fn is_dangerous(raw: &str) -> bool {
    let name = sanitize(raw).to_lowercase();
    raw.chars().any(is_deceptive)
        || split_ext(&name)
            .1
            .strip_prefix('.')
            .is_some_and(|e| DANGEROUS.contains(&e.trim()))
        || name == "autorun.inf"
        || name == "desktop.ini"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_names_become_plain_names() {
        for (raw, want) in [
            ("../../Windows/x.dll", ".._.._Windows_x.dll"),
            ("C:\\a\\b.txt", "C__a_b.txt"),
            ("\\\\srv\\share\\f", "__srv_share_f"),
            ("\\\\?\\C:\\f", "____C__f"),
            ("a.txt:evil", "a.txt_evil"),
            ("a\0b\r\nc", "a_b__c"),
            ("name. . .", "name"),
            ("..", "file"),
            ("", "file"),
            ("  ", "file"),
            ("CON", "_CON"),
            ("con.txt", "_con.txt"),
            ("NUL .tar.gz", "_NUL .tar.gz"),
            ("com1.log", "_com1.log"),
            ("LPT¹", "_LPT¹"),
            ("com10.log", "com10.log"),
            ("photo\u{202E}gpj.exe", "photogpj.exe"),
            (
                "<img src=x onerror=alert(1)>.png",
                "_img src=x onerror=alert(1)_.png",
            ),
        ] {
            assert_eq!(sanitize(raw), want, "{raw:?}");
        }
    }

    #[test]
    fn real_names_survive() {
        for n in [
            "Báo cáo tháng 12.pdf",
            "写真 ファイル.jpg",
            "🎉 party.mov",
            "no_extension",
            ".gitignore",
            "a b.tar.gz",
        ] {
            assert_eq!(sanitize(n), n);
        }
        // Decomposed (iOS) and composed forms must not become two different files.
        assert_eq!(sanitize("e\u{301}.txt"), "é.txt");
    }

    #[test]
    fn long_names_keep_their_extension() {
        let s = sanitize(&format!("{}.jpeg", "ộ".repeat(500)));
        assert!(s.ends_with(".jpeg") && s.encode_utf16().count() <= 200);
        let s = sanitize(&format!("{}.png", "🎉".repeat(500)));
        assert!(s.encode_utf16().count() <= 200);
    }

    #[test]
    fn danger() {
        for n in [
            "a.exe",
            "a.pdf.EXE",
            "x.Lnk",
            "a.js ",
            "x\u{202E}fdp.exe",
            "a.txt\u{202E}",
            "run.ps1",
            "a.dll",
            "a.exe.",
        ] {
            assert!(is_dangerous(n), "{n:?}");
        }
        for n in ["a.pdf", "video.mov", "exe", "báo cáo.docx"] {
            assert!(!is_dangerous(n), "{n:?}");
        }
        assert_eq!(numbered("a.tar.gz", 2), "a.tar (2).gz");
        assert_eq!(numbered(".env", 1), ".env (1)");
    }
}
