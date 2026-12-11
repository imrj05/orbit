import Darwin
import Dispatch
import MachO

// macOS charges TCC checks (Screen Recording, Accessibility) to a process's
// *responsible* process. A plain fork/exec inherits it, so without this the
// helper would run on Orbit's grants (or the terminal's under `bacon run`), and a
// grant meant for this helper would land on Orbit, where pi's `bash` and every
// other child inherit it. Relaunch once with responsibility disclaimed so the
// helper is its own responsible process and macOS keys grants to this bundle.
//
// Both symbols are private libsystem SPI (macOS 10.14+, also used by Chromium
// and LLDB). Resolve them at run time and fail closed if either is missing: never
// fall back to running on the caller's grants.
enum Responsibility {
    private typealias Disclaim = @convention(c) (UnsafeMutablePointer<posix_spawnattr_t?>, Int32) -> Int32
    private typealias Responsible = @convention(c) (pid_t) -> pid_t
    private static let relaunched = "ORBIT_COMPUTER_USE_DISCLAIMED"

    private static func symbol<T>(_ name: String, as _: T.Type) -> T? {
        // RTLD_DEFAULT
        guard let address = dlsym(UnsafeMutableRawPointer(bitPattern: -2), name) else { return nil }
        return unsafeBitCast(address, to: T.self)
    }

    /// Returns when this process is its own responsible process. Otherwise
    /// relaunches itself disclaimed, relays its exit status, and never returns.
    static func ensureOwn() {
        guard let responsible = symbol("responsibility_get_pid_responsible_for_pid", as: Responsible.self) else {
            refuse()
        }
        if responsible(getpid()) == getpid() { return }
        // The relaunch must already be disclaimed: never loop, never run as is.
        if getenv(relaunched) != nil { refuse() }
        guard let disclaim = symbol("responsibility_spawnattrs_setdisclaim", as: Disclaim.self) else { refuse() }
        relaunch(disclaim)
    }

    private static func refuse() -> Never {
        // A fixed line; the extension maps unknown reasons to a generic message.
        _ = "Permission check unavailable.\n".withCString { write(STDERR_FILENO, $0, strlen($0)) }
        exit(1)
    }

    private static func relaunch(_ disclaim: Disclaim) -> Never {
        var size = UInt32(PATH_MAX)
        var path = [CChar](repeating: 0, count: Int(size) + 1)
        guard _NSGetExecutablePath(&path, &size) == 0 else { refuse() }

        var attrs: posix_spawnattr_t?
        var actions: posix_spawn_file_actions_t?
        guard posix_spawnattr_init(&attrs) == 0 else { refuse() }
        guard posix_spawn_file_actions_init(&actions) == 0 else { refuse() }
        defer { posix_spawnattr_destroy(&attrs); posix_spawn_file_actions_destroy(&actions) }
        // Hand over only stdio. The child resets the signals this process changes.
        var defaults = sigset_t()
        sigemptyset(&defaults)
        for number in [SIGTERM, SIGINT, SIGHUP, SIGALRM, SIGPIPE] { sigaddset(&defaults, number) }
        guard posix_spawnattr_setflags(&attrs, Int16(POSIX_SPAWN_CLOEXEC_DEFAULT | POSIX_SPAWN_SETSIGDEF)) == 0,
              posix_spawnattr_setsigdefault(&attrs, &defaults) == 0,
              (0...2).allSatisfy({ posix_spawn_file_actions_adddup2(&actions, $0, $0) == 0 }),
              disclaim(&attrs, 1) == 0 else { refuse() }

        setenv(relaunched, "1", 1)
        let argv = CommandLine.unsafeArgv
        var child: pid_t = 0
        guard posix_spawn(&child, path, &actions, &attrs, argv, environ) == 0 else { refuse() }

        // Relay a polite stop so the worker runs its own cleanup (a recording's
        // staging file). SIGKILL can't be relayed; the worker's watchdog sees
        // this process vanish and exits on its own.
        let worker = child
        let caller = getppid()
        var sources: [any DispatchSourceProtocol] = []
        for number in [SIGTERM, SIGINT, SIGHUP] {
            signal(number, SIG_IGN)
            let source = DispatchSource.makeSignalSource(signal: number, queue: .global())
            source.setEventHandler { @Sendable in kill(worker, number) }
            source.resume()
            sources.append(source)
        }
        // If the caller dies without a signal, stop the worker the same way.
        let watchdog = DispatchSource.makeTimerSource(queue: .global())
        watchdog.schedule(deadline: .now(), repeating: .milliseconds(200))
        watchdog.setEventHandler { @Sendable in if getppid() != caller { kill(worker, SIGTERM) } }
        watchdog.resume()
        sources.append(watchdog)

        var status: Int32 = 0
        while waitpid(worker, &status, 0) == -1 {
            guard errno == EINTR else { exit(1) }
        }
        withExtendedLifetime(sources) {}
        // WIFEXITED / WEXITSTATUS: a signalled worker is a failure.
        exit((status & 0x7f) == 0 ? (status >> 8) & 0xff : 1)
    }
}
