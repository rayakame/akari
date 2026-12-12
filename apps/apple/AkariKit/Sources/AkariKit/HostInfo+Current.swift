import Foundation

extension HostInfo {
    /// This Mac: the macOS version, the kernel release and the user's BCP 47 locale.
    public static var current: HostInfo {
        HostInfo(
            osVersion: runningMacOSVersion(),
            kernelRelease: runningKernelRelease(),
            systemLocale: Locale.current.identifier(.bcp47)
        )
    }
}

// As Chromium prints it for the official client: always three numbers.
private func runningMacOSVersion() -> String {
    let version = ProcessInfo.processInfo.operatingSystemVersion
    return "\(version.majorVersion).\(version.minorVersion).\(version.patchVersion)"
}

private func runningKernelRelease() -> String {
    var name = utsname()
    guard uname(&name) == 0 else {
        return ""
    }
    return withUnsafeBytes(of: &name.release) { bytes in
        String(decoding: bytes.prefix { $0 != 0 }, as: UTF8.self)
    }
}
