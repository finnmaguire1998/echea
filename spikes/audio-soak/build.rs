//! Refuses to build a sanitizer run that would check nothing.

fn main() {
    println!("cargo::rerun-if-env-changed=RTSAN_ENABLE");
    // Without this variable, rtsan-standalone does nothing and says nothing.
    if std::env::var_os("CARGO_FEATURE_RTSAN").is_some()
        && std::env::var_os("RTSAN_ENABLE").is_none()
    {
        println!("cargo::error=set RTSAN_ENABLE=1 to use the rtsan feature");
    }
}
