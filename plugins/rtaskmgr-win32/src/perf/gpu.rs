//! Сводка счётчиков GPU за один проход: каждый массив PDH читается один раз за такт,
//! а имена типов движков (их немного: 3D, Copy, VideoDecode ...) хранятся в одном списке, без строки на каждый экземпляр.
use super::*;

/// Номер типа движка в `types`; новый тип добавляется в конец.
fn type_index(types: &mut Vec<String>, ty: &str) -> usize {
    match types.iter().position(|t| t == ty) {
        Some(i) => i,
        None => {
            types.push(ty.to_string());
            types.len() - 1
        }
    }
}

/// Заполняет поля GPU в `s` из экземпляров `GPU Engine(*)`, `GPU Adapter Memory(*)\Dedicated Usage` и `...\Shared Usage`.
pub(super) fn fold(eng: &[(String, f64)], ded: &[(String, f64)], shr: &[(String, f64)], s: &mut Sample) {
    let mut types: Vec<String> = Vec::new();
    let mut by_type: Vec<f64> = Vec::new();
    let (mut by_pid_type, mut per_type): (HashMap<(u32, usize), f64>, HashMap<((u32, i32), usize), f64>) = Default::default();
    for (name, v) in eng {
        let ty = type_index(&mut types, name.rsplit("engtype_").next().unwrap_or(""));
        if ty == by_type.len() {
            by_type.push(0.0);
        }
        by_type[ty] += v;
        let pid = name.strip_prefix("pid_").and_then(|r| r.split('_').next()).and_then(|p| p.parse::<u32>().ok());
        if let Some(pid) = pid {
            *by_pid_type.entry((pid, ty)).or_default() += v;
        }
        // те же данные по каждому адаптеру (LUID)
        if let Some(l) = parse_luid(name) {
            *per_type.entry((l, ty)).or_default() += v;
        }
    }
    s.gpu_total = by_type.iter().cloned().fold(0.0, f64::max).min(100.0) as f32;
    s.gpu_types = types.iter().cloned().zip(by_type.iter().map(|v| v.min(100.0) as f32)).collect();
    for ((pid, _), v) in by_pid_type {
        let e = s.gpu_by_pid.entry(pid).or_insert(0.0);
        *e = e.max(v.min(100.0) as f32);
    }
    for ((l, ty), v) in per_type {
        let g = s.gpus.entry(l).or_default();
        g.types.insert(types[ty].clone(), v.min(100.0) as f32);
        g.total = g.total.max(v.min(100.0) as f32);
    }
    s.gpu_ded = ded.iter().map(|x| x.1).sum::<f64>() as u64;
    s.gpu_shr = shr.iter().map(|x| x.1).sum::<f64>() as u64;
    for (name, v) in ded {
        if let Some(l) = parse_luid(name) {
            s.gpus.entry(l).or_default().ded += *v as u64;
        }
    }
    for (name, v) in shr {
        if let Some(l) = parse_luid(name) {
            s.gpus.entry(l).or_default().shr += *v as u64;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Прежний расчёт из `Perf::sample` (до свёртки в один проход), для сравнения.
    fn fold_before(eng: &[(String, f64)], ded: &[(String, f64)], shr: &[(String, f64)], s: &mut Sample) {
        let (mut by_type, mut by_pid_type): (HashMap<String, f64>, HashMap<(u32, String), f64>) = Default::default();
        for (name, v) in eng {
            let pid = name.strip_prefix("pid_").and_then(|r| r.split('_').next()).and_then(|p| p.parse::<u32>().ok());
            let ty = name.rsplit("engtype_").next().unwrap_or("").to_string();
            *by_type.entry(ty.clone()).or_default() += v;
            if let Some(pid) = pid {
                *by_pid_type.entry((pid, ty)).or_default() += v;
            }
        }
        s.gpu_total = by_type.values().cloned().fold(0.0, f64::max).min(100.0) as f32;
        s.gpu_types = by_type.iter().map(|(k, v)| (k.clone(), v.min(100.0) as f32)).collect();
        for ((pid, _), v) in by_pid_type {
            let e = s.gpu_by_pid.entry(pid).or_insert(0.0);
            *e = e.max(v.min(100.0) as f32);
        }
        s.gpu_ded = ded.iter().map(|x| x.1).sum::<f64>() as u64;
        s.gpu_shr = shr.iter().map(|x| x.1).sum::<f64>() as u64;
        let mut per_type: HashMap<((u32, i32), String), f64> = HashMap::new();
        for (name, v) in eng {
            if let Some(l) = parse_luid(name) {
                let ty = name.rsplit("engtype_").next().unwrap_or("").to_string();
                *per_type.entry((l, ty)).or_default() += v;
            }
        }
        for ((l, ty), v) in per_type {
            let g = s.gpus.entry(l).or_default();
            g.types.insert(ty, v.min(100.0) as f32);
            g.total = g.total.max(v.min(100.0) as f32);
        }
        for (name, v) in ded {
            if let Some(l) = parse_luid(name) {
                s.gpus.entry(l).or_default().ded += *v as u64;
            }
        }
        for (name, v) in shr {
            if let Some(l) = parse_luid(name) {
                s.gpus.entry(l).or_default().shr += *v as u64;
            }
        }
    }

    fn sorted<K: Ord + Clone, V: Clone>(m: &HashMap<K, V>) -> Vec<(K, V)> {
        let mut v: Vec<_> = m.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    fn assert_same(a: &Sample, b: &Sample) {
        assert_eq!((a.gpu_total, a.gpu_ded, a.gpu_shr), (b.gpu_total, b.gpu_ded, b.gpu_shr));
        assert_eq!(sorted(&a.gpu_types), sorted(&b.gpu_types));
        assert_eq!(sorted(&a.gpu_by_pid), sorted(&b.gpu_by_pid));
        assert_eq!(sorted(&a.gpus).len(), sorted(&b.gpus).len());
        for ((la, ga), (lb, gb)) in sorted(&a.gpus).iter().zip(sorted(&b.gpus).iter()) {
            assert_eq!((la, ga.total, ga.ded, ga.shr), (lb, gb.total, gb.ded, gb.shr));
            assert_eq!(sorted(&ga.types), sorted(&gb.types));
        }
    }

    #[test]
    fn one_pass_matches_the_previous_two_pass_fold() {
        let tys = ["3D", "Copy", "VideoDecode", "VideoEncode", "Compute_0"];
        let luids = ["0x00000000_0x0000E4F8", "0x00000000_0x0001A2B3"];
        let mut eng = Vec::new();
        for pid in [4u32, 1200, 1200, 5032, 77777] {
            for (li, luid) in luids.iter().enumerate() {
                for (ti, ty) in tys.iter().enumerate() {
                    let v = ((pid as usize * 7 + li * 13 + ti * 31) % 97) as f64 * 0.73;
                    eng.push((format!("pid_{pid}_luid_{luid}_phys_0_eng_{ti}_engtype_{ty}"), v));
                }
            }
        }
        eng.push(("pid_9_luid_0x00000000_0x0000E4F8_phys_0_eng_0_engtype_3D".into(), 250.0)); // выше 100%: обрезается
        eng.push(("garbage without fields".into(), 3.5)); // ни pid, ни LUID: идёт только в общий тип
        eng.push(("pid_x_luid_bad_engtype_3D".into(), 1.25));
        let ded = vec![(format!("luid_{}_phys_0", luids[0]), 1.9e9), (format!("luid_{}_phys_0", luids[1]), 5.5e8 + 0.7), ("nope".to_string(), 12.0)];
        let shr = vec![(format!("luid_{}_phys_0", luids[0]), 3.3e8 + 0.9), (format!("luid_{}_phys_0", luids[0]), 2.0)];
        let (mut a, mut b) = (Sample::default(), Sample::default());
        fold(&eng, &ded, &shr, &mut a);
        fold_before(&eng, &ded, &shr, &mut b);
        assert_same(&a, &b);
        assert_eq!(a.gpus.len(), 2);
        assert_eq!(a.gpu_types.len(), tys.len() + 1); // плюс тип из строки без «engtype_»
    }

    #[test]
    fn empty_counters_give_an_empty_sample() {
        let mut s = Sample::default();
        fold(&[], &[], &[], &mut s);
        assert_eq!((s.gpu_total, s.gpu_ded, s.gpu_shr), (0.0, 0, 0));
        assert!(s.gpu_types.is_empty() && s.gpu_by_pid.is_empty() && s.gpus.is_empty());
    }
}
