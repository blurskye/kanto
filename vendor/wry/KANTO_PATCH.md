# Android custom-protocol failure handling

Vendored from crates.io wry 0.53.5, checksum
`728b7d4c8ec8d81cab295e0b5b8a4c263c0d41a785fb8f8c4df284e5411140a2`.
Only the custom-protocol response handoff in `src/android/mod.rs` is changed,
with its implementation/tests in `src/android/protocol_response.rs`.

The phone's 2026-09-25 crash log also records a fatal `unwrap` of `Timeout` from
`handleRequest`. Waiting ten seconds for a media response, or delivering a late
response after its receiver closes, must not abort the whole application.

Timeout/disconnection now returns HTTP 504 with `Cache-Control: no-store`;
late replies are dropped with a content-free diagnostic. The existing ten-second
bound remains. No network fallback, silent success, version upgrade or JavaScript
change is introduced. `scripts/check-native-media.sh` runs the actual handoff
functions for normal, timed-out, late and abandoned replies.
