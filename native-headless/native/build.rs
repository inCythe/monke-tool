fn main() {
    let path=std::path::Path::new("../profiles.tsv");
    println!("cargo:rerun-if-changed={}",path.display());
    let text=std::fs::read_to_string(path).unwrap();
    let mut output=String::from("const PROFILES: &[Profile] = &[\n");
    for line in text.lines().filter(|s| !s.starts_with('#') && !s.trim().is_empty()) {
        let f:Vec<_>=line.split_whitespace().collect();assert_eq!(f.len(),5);assert_eq!(f[1].len(),40);
        let bytes:Vec<_>=(0..40).step_by(2).map(|i|u8::from_str_radix(&f[1][i..i+2],16).unwrap().to_string()).collect();
        output+=&format!("Profile {{ build: [{}], vtable: 0x{}, prepare: 0x{}, draw: 0x{} }},\n",bytes.join(","),f[2],f[3],f[4]);
    }
    output+="];";
    std::fs::write(std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("profiles.rs"),output).unwrap();
}
