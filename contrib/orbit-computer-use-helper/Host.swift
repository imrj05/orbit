import Darwin
import Foundation
import Security

// `serve` takes input, screenshots and the clipboard on stdin with no consent dialog,
// because Orbit owns approval. So it answers only to the Orbit that ships this helper: a
// process pi's `bash` (or anything else) starts would otherwise drive it with none of
// Orbit's grants, cards, badge or Stop. Checked once before the serve loop starts; the
// lifeline watchdog then exits if that parent ever changes.
enum Host {
    static func requireOrbit() throws {
        guard let own = executablePath(getpid()),
              let location = Policy.hostLocation(helperExecutable: own) else { throw Refusal.unavailable }
        // `Responsibility.ensureOwn` relaunched this process from a trampoline of the same
        // executable: the host is the trampoline's parent.
        var host = getppid()
        if host > 1, executablePath(host) == own { host = parent(of: host) ?? 0 }
        guard host > 1, let hostPath = executablePath(host) else { throw Refusal.unavailable }

        let expected: String
        switch location {
        case .executable(let path): expected = path
        case .app(let bundle):
            guard let path = Bundle(path: bundle)?.executableURL?.path else { throw Refusal.unavailable }
            expected = path
        }
        guard canonical(hostPath) == canonical(expected) else { throw Refusal.unavailable }

        // A shipping helper signed by a team (Developer ID) also needs its host signed by
        // that team, so a copy of the helper beside a stand-in "host" is refused. The Alpha
        // helper may carry an Apple Development identity inside an ad-hoc host, and an
        // ad-hoc helper has no team: those rely on the path alone.
        if case .app = location, Bundle.main.bundleIdentifier?.hasSuffix(".alpha.computer-use") != true,
           let team = ownTeam() {
            try requireTeam(team, pid: host)
        }
    }

    private static func executablePath(_ pid: pid_t) -> String? {
        var buffer = [CChar](repeating: 0, count: 4 * Int(MAXPATHLEN))
        let length = proc_pidpath(pid, &buffer, UInt32(buffer.count))
        guard length > 0 else { return nil }
        return String(decoding: buffer[..<Int(length)].map { UInt8(bitPattern: $0) }, as: UTF8.self)
    }

    private static func parent(of pid: pid_t) -> pid_t? {
        var info = proc_bsdinfo()
        let size = Int32(MemoryLayout<proc_bsdinfo>.size)
        guard proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, size) == size else { return nil }
        return pid_t(info.pbi_ppid)
    }

    private static func canonical(_ path: String) -> String {
        URL(fileURLWithPath: path).resolvingSymlinksInPath().standardizedFileURL.path
    }

    private static func ownTeam() -> String? {
        var code: SecCode?
        var staticCode: SecStaticCode?
        var info: CFDictionary?
        guard SecCodeCopySelf([], &code) == errSecSuccess, let code,
              SecCodeCopyStaticCode(code, [], &staticCode) == errSecSuccess, let staticCode,
              SecCodeCopySigningInformation(staticCode, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
              let team = (info as? [String: Any])?[kSecCodeInfoTeamIdentifier as String] as? String else { return nil }
        return team
    }

    private static func requireTeam(_ team: String, pid: pid_t) throws {
        // A team id is ten uppercase letters and digits; anything else never reaches the
        // requirement string.
        guard team.count == 10, team.allSatisfy({ $0.isASCII && ($0.isUppercase || $0.isNumber) }) else { throw Refusal.unavailable }
        var code: SecCode?
        var requirement: SecRequirement?
        let attributes = [kSecGuestAttributePid: pid] as CFDictionary
        guard SecCodeCopyGuestWithAttributes(nil, attributes, [], &code) == errSecSuccess, let code,
              SecRequirementCreateWithString("anchor apple generic and certificate leaf[subject.OU] = \"\(team)\"" as CFString,
                                             [], &requirement) == errSecSuccess, let requirement,
              SecCodeCheckValidity(code, [], requirement) == errSecSuccess else { throw Refusal.unavailable }
    }
}
