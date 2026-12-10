// The default 1 MB Windows main-thread stack overflows in rune-kit's
// Markdown inline-code rendering (deep span/pill resolution recursion;
// upstream's own tests run on larger test-thread stacks and pass).
// Reserve 64 MB for the main thread — virtual reservation, committed on
// demand, so the cost is negligible. Verified: `--scene markdown-demo`
// with an inline-code sample crashes without this and renders with it.
fn main() {
    println!("cargo:rustc-link-arg=/STACK:67108864");
}
