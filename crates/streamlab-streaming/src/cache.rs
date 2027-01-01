use sha2::{Digest, Sha256};
use std::path::Path;

pub(crate) fn filename(input: &Path, size: u64, modified_ns: u128, convert_audio: bool) -> String {
    let mut digest = Sha256::new();
    digest.update(b"streamlab-h264-v1");
    digest.update(input.as_os_str().as_encoded_bytes());
    digest.update(size.to_le_bytes());
    digest.update(modified_ns.to_le_bytes());
    digest.update([u8::from(convert_audio)]);
    format!("{:x}.mp4", digest.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_source_version_and_audio_policy() {
        let input = Path::new("/data/a.webm");
        let key = filename(input, 123, 456, false);
        assert_eq!(key, filename(input, 123, 456, false));
        assert_ne!(key, filename(Path::new("/data/b.webm"), 123, 456, false));
        assert_ne!(key, filename(input, 124, 456, false));
        assert_ne!(key, filename(input, 123, 457, false));
        assert_ne!(key, filename(input, 123, 456, true));
    }
}
