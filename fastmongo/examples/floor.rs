// The std floor: what an EMPTY std binary costs under this profile.
// Nothing here is fastmongo — this is the price of the runtime alone.
fn main() {
    // Touch std::io so the io machinery is actually linked, as it is in the
    // real binary. A truly empty main lets the linker drop more than a real
    // program can.
    let _ = std::io::stdout();
}
