fn main() {
    println!("cargo:rerun-if-changed=csrc/shim.c");
    cc::Build::new().file("csrc/shim.c").warnings(true).compile("discrip_shim");
    println!("cargo:rustc-link-lib=dvdread");
}
