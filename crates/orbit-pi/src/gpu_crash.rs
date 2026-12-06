//! A clean exit when the GPU is lost (issue #213).
//!
//! When a driver resets the app's GPU context (an i915 hang on Linux, say), the
//! pinned GPUI renderer (`blade-graphics`) panics on the main thread with
//! "GPU has crashed". The device is gone, so nothing can draw again in this
//! process, and unwinding from that panic poisons the renderer's lock, so a
//! second `PoisonError` panic buries the first under a confusing double abort.
//!
//! The hook recognises that one panic, writes a single plain line to stderr
//! (the journal, for a desktop launch) and exits before unwinding starts. Every
//! other panic goes to the previous hook unchanged. Exiting closes pi's stdio
//! pipes, so each session's `pi --mode rpc` child sees EOF and ends with us.

/// Exit code for a lost GPU, distinct from a generic panic's 101.
const EXIT_GPU_LOST: i32 = 3;

/// Whether a panic message is the renderer reporting a lost device.
fn is_gpu_loss(message: &str) -> bool {
    const MARKERS: [&str; 2] = ["GPU has crashed", "ERROR_DEVICE_LOST"];
    MARKERS.iter().any(|marker| message.contains(marker))
}

fn payload_message<'a>(info: &'a std::panic::PanicHookInfo<'_>) -> Option<&'a str> {
    let payload = info.payload();
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
}

/// Install the hook. Call once, before GPUI starts.
pub fn install_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if payload_message(info).is_some_and(is_gpu_loss) {
            let at = info
                .location()
                .map(|l| format!(" ({}:{})", l.file(), l.line()))
                .unwrap_or_default();
            eprintln!(
                "orbit-pi: the GPU stopped responding and the graphics driver reset \
                 this window's context{at}. Orbit cannot draw again in this process \
                 and is exiting; your sessions are saved — reopen Orbit to continue. \
                 If this repeats, check the kernel log for a GPU hang and report it \
                 to your graphics driver."
            );
            std::process::exit(EXIT_GPU_LOST);
        }
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::is_gpu_loss;

    #[test]
    fn the_renderers_device_loss_panic_is_recognised() {
        // blade-graphics 0.7.1, vulkan/command.rs:441 (the #213 journal).
        assert!(is_gpu_loss(
            "GPU has crashed, and no debug information is available."
        ));
        assert!(is_gpu_loss("vkQueueSubmit failed: ERROR_DEVICE_LOST"));
    }

    #[test]
    fn other_panics_pass_through() {
        assert!(!is_gpu_loss(
            "called `Result::unwrap()` on an `Err` value: PoisonError { .. }"
        ));
        assert!(!is_gpu_loss("index out of bounds"));
    }
}
