//! The clock every browser stamp is on, in microseconds: CLOCK_MONOTONIC on Linux and
//! macOS, QueryPerformanceCounter on Windows. The engine, the runtime and this tool read the
//! same one, so their stamps line up.

pub use kanto_platform::browser_capture::monotonic_micros as now_us;

#[cfg(test)]
mod tests {
    #[test]
    fn the_clock_only_goes_forward() {
        let first = super::now_us();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let second = super::now_us();
        assert!(second >= first + 1_000, "{first} then {second}");
    }
}
