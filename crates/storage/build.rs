fn main() {
    // SQLx embeds migrations at compile time. Track directory additions as well
    // as edits so a new migration cannot be omitted from an otherwise fresh CLI.
    println!("cargo:rerun-if-changed=../../migrations");
}
