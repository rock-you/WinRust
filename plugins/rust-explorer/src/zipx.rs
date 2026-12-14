//! Re-exports the shared ZIP engine from `winrust_common::zipx` while preserving cross-check tests against `zip`.
pub use winrust_common::zipx::*;

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::{self, Read}, path::PathBuf};

    fn sample(n: usize, seed: u32) -> Vec<u8> {
        let words = ["alpha", "beta", "gamma", "delta", "epsilon", " ", "\n", "0123456789", "zip"];
        let (mut s, mut v) = (seed, Vec::new());
        while v.len() < n {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            v.extend_from_slice(words[(s >> 24) as usize % words.len()].as_bytes());
            if s >> 20 & 7 == 0 {
                v.push((s >> 8) as u8);
            }
        }
        v.truncate(n);
        v
    }

    fn noise(n: usize) -> Vec<u8> {
        let mut s = 12345u32;
        (0..n).map(|_| { s = s.wrapping_mul(1103515245).wrapping_add(12345); (s >> 16) as u8 }).collect()
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rx-zipx-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn zip64_fields_with_a_small_limit() {
        let d = tmp("z64");
        fs::write(d.join("a.txt"), sample(5000, 21)).unwrap();
        fs::write(d.join("b.txt"), sample(9000, 22)).unwrap();
        let mut w = Writer::new(fs::File::create(d.join("o.zip")).unwrap()).with_limit(100);
        w.add_dir("dir", (0, 0x21)).unwrap();
        w.add_prepared(prepare("dir/a.txt".into(), &d.join("a.txt")).unwrap()).unwrap();
        w.add_stream("dir/b.txt".into(), &d.join("b.txt"), |_| true).unwrap();
        w.finish().unwrap();
        extract(&d.join("o.zip"), &d.join("back"), |_| {}, |_| true).unwrap();
        assert_eq!(fs::read(d.join("a.txt")).unwrap(), fs::read(d.join("back/dir/a.txt")).unwrap());
        assert_eq!(fs::read(d.join("b.txt")).unwrap(), fs::read(d.join("back/dir/b.txt")).unwrap());
        let mut z = zip::ZipArchive::new(fs::File::open(d.join("o.zip")).unwrap()).unwrap();
        for (n, f) in [("dir/a.txt", "a.txt"), ("dir/b.txt", "b.txt")] {
            let mut got = vec![];
            z.by_name(n).unwrap().read_to_end(&mut got).unwrap();
            assert_eq!(got, fs::read(d.join(f)).unwrap(), "{n}");
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    #[ignore]
    fn bench() {
        use std::io::Write;
        let mut text = vec![];
        let mut stack = vec![PathBuf::from(r"..\\..\\plugins"), PathBuf::from(r"..\\..\\src")];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() && p.file_name().is_some_and(|n| n != "target") {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    text.extend(fs::read(p).unwrap());
                }
            }
        }
        let mut exe = fs::read(r"C:\Windows\System32\kernel32.dll").unwrap_or_default();
        exe.truncate(2 << 20);
        for (name, data) in [("sources", text), ("dll", exe), ("noise", noise(2 << 20))] {
            if data.is_empty() {
                continue;
            }
            let t = std::time::Instant::now();
            let ours = deflate(&data);
            let t_ours = t.elapsed();
            let t = std::time::Instant::now();
            let mut w = zip::ZipWriter::new(io::Cursor::new(vec![]));
            w.start_file("a", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
            w.write_all(&data).unwrap();
            let theirs = w.finish().unwrap().into_inner().len();
            let t_theirs = t.elapsed();
            let t = std::time::Instant::now();
            let mut back = vec![];
            inflate(&ours[..], &mut back, &mut |_| true).unwrap();
            println!("BENCH {name} {} B: ours {} B in {:?} (inflate {:?}), zip crate {} B in {:?}", data.len(), ours.len(), t_ours, t.elapsed(), theirs, t_theirs);
        }
    }
}
