use std::{
    env, fs,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
};

fn main() -> io::Result<()> {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let frontend = root.join("../../frontend");
    let dist = frontend.join("dist");
    println!(
        "cargo:rerun-if-changed={}",
        if dist.is_dir() { &dist } else { &frontend }.display()
    );
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let mut generated = BufWriter::new(fs::File::create(out.join("frontend_assets.rs"))?);

    writeln!(generated, "static ASSETS: &[(&str, &[u8])] = &[")?;
    if dist.join("index.html").is_file() {
        let root = dist.canonicalize()?;
        add_assets(&root, &root, &mut generated)?;
    }
    writeln!(generated, "];")?;
    generated.flush()
}

fn add_assets(root: &Path, dir: &Path, out: &mut impl Write) -> io::Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_unstable_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            add_assets(root, &path, out)?;
        } else if kind.is_file() {
            let name = path
                .strip_prefix(root)
                .expect("frontend asset is under root");
            let name = name
                .iter()
                .map(|part| {
                    part.to_str().ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidData, "non-UTF-8 frontend asset name")
                    })
                })
                .collect::<Result<Vec<_>, _>>()?
                .join("/");
            let embedded_path = path.to_str().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "non-UTF-8 frontend asset path")
            })?;
            writeln!(out, "    ({name:?}, include_bytes!({embedded_path:?})),")?;
        }
    }
    Ok(())
}
