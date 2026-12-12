use std::process::Command;

use akari_core::properties::{Arch, DesktopOs, HostInfo};

pub fn host_info() -> Result<HostInfo, String> {
    let os = OS.ok_or("akari-cli runs on macOS and Linux only")?;
    let arch = Arch::current().ok_or("Discord has no desktop client for this CPU")?;
    let kernel_release = output("uname", &["-r"]).unwrap_or_else(|| "unknown".to_owned());
    Ok(HostInfo {
        os,
        os_version: os_version(os, product_version(), &kernel_release),
        kernel_release,
        arch,
        system_locale: locale_from_lang(std::env::var("LANG").ok().as_deref()),
    })
}

#[cfg(target_os = "macos")]
const OS: Option<DesktopOs> = Some(DesktopOs::MacOs);
#[cfg(target_os = "linux")]
const OS: Option<DesktopOs> = Some(DesktopOs::Linux);
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
const OS: Option<DesktopOs> = None;

#[cfg(target_os = "macos")]
fn product_version() -> Option<String> {
    output("sw_vers", &["-productVersion"])
}

// Elsewhere the kernel release is the version.
#[cfg(not(target_os = "macos"))]
fn product_version() -> Option<String> {
    None
}

// What Electron's `process.getSystemVersion()` reports, as the official client sends it.
fn os_version(os: DesktopOs, product_version: Option<String>, kernel_release: &str) -> String {
    match os {
        DesktopOs::MacOs => product_version.unwrap_or_default(),
        DesktopOs::Linux => kernel_release.to_owned(),
    }
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    Command::new(program)
        .args(args)
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

// `de_DE.UTF-8` → `de-DE`; `C` and `POSIX` mean no locale.
fn locale_from_lang(lang: Option<&str>) -> String {
    let tag = lang
        .and_then(|lang| lang.split(['.', '@']).next())
        .filter(|tag| !tag.is_empty() && *tag != "C" && *tag != "POSIX");
    match tag {
        Some(tag) => tag.replace('_', "-"),
        None => "en-US".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_info_describes_this_machine() {
        let host = host_info().unwrap();

        let release = &host.kernel_release;
        assert!(
            release.starts_with(|c: char| c.is_ascii_digit()) && release.contains('.'),
            "{release}"
        );
        assert_eq!(Some(host.arch), Arch::current());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_sends_its_kernel_release_as_the_version() {
        let host = host_info().unwrap();

        assert_eq!(host.os, DesktopOs::Linux);
        assert_eq!(host.os_version, host.kernel_release);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_sends_its_product_version() {
        let host = host_info().unwrap();

        assert_eq!(host.os, DesktopOs::MacOs);
        let version = &host.os_version;
        assert!(
            version.split('.').all(|part| part.parse::<u32>().is_ok()),
            "{version}"
        );
        assert_ne!(host.os_version, host.kernel_release);
    }

    #[test]
    fn output_of_a_missing_program_is_none() {
        assert_eq!(output("akari-no-such-program", &[]), None);
    }

    #[test]
    fn output_of_a_silent_program_is_none() {
        assert_eq!(output("sh", &["-c", "printf ''"]), None);
        assert_eq!(output("sh", &["-c", "printf ' \\n'"]), None);
    }

    #[test]
    fn output_is_trimmed() {
        assert_eq!(
            output("sh", &["-c", "printf '  25.1.0\\n'"]),
            Some("25.1.0".to_owned())
        );
    }

    #[test]
    fn macos_sends_its_product_version_and_linux_its_kernel_release() {
        let kernel = "25.1.0";

        assert_eq!(
            os_version(DesktopOs::MacOs, Some("26.1".to_owned()), kernel),
            "26.1"
        );
        assert_eq!(os_version(DesktopOs::MacOs, None, kernel), "");
        assert_eq!(os_version(DesktopOs::Linux, None, "6.8.0-45"), "6.8.0-45");
    }

    #[test]
    fn posix_locales_become_bcp47_tags() {
        assert_eq!(locale_from_lang(Some("de_DE.UTF-8")), "de-DE");
        assert_eq!(locale_from_lang(Some("pt_BR.UTF-8@euro")), "pt-BR");
        assert_eq!(locale_from_lang(Some("fr")), "fr");
    }

    #[test]
    fn missing_or_c_locales_fall_back_to_english() {
        assert_eq!(locale_from_lang(None), "en-US");
        assert_eq!(locale_from_lang(Some("")), "en-US");
        assert_eq!(locale_from_lang(Some("C")), "en-US");
        assert_eq!(locale_from_lang(Some("POSIX")), "en-US");
        assert_eq!(locale_from_lang(Some("C.UTF-8")), "en-US");
    }
}
