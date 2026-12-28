//! Lettered Windows volumes backed by several physical disks.
use super::{PoolTopology, VolumeSummary, is_pool_fs};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Raid0,
    Raid1,
    Raid5,
    Spanned,
}

pub(super) fn candidate(v: &VolumeSummary) -> bool {
    !v.letters.is_empty() && !is_pool_fs(&v.fs_name)
        && v.extents.iter().skip(1).any(|e| e.disk_number != v.extents[0].disk_number)
}

pub(super) fn groups(volumes: &[VolumeSummary], drivepool: &[usize]) -> Vec<PoolTopology> {
    let mut groups = Vec::new();
    for (i, v) in volumes.iter().enumerate() {
        if !candidate(v) || drivepool.contains(&i) {
            continue;
        }
        let mut members: Vec<_> = v.extents.iter().map(|e| e.disk_number).collect();
        members.sort_unstable();
        members.dedup();
        let raw: u128 = v.extents.iter().map(|e| u128::from(e.length)).sum();
        let size = u128::from(v.total_bytes);
        // Allow 2% for formatting. Missing capacity is not evidence of parity.
        let layout = if raw > 0 && members.len() == 2 && (2 * size).abs_diff(raw) * 100 <= 2 * raw {
            Layout::Raid1
        } else if members.len() >= 3 && size > 0 && size * 100 < 98 * raw {
            Layout::Raid5
        } else if v.striped && raw > 0 && size.abs_diff(raw) * 100 <= 2 * raw {
            Layout::Raid0
        } else {
            Layout::Spanned
        };
        groups.push(PoolTopology {
            layout: Some(layout), letters: v.letters.join(" "), capacity: v.total_bytes,
            free: v.free_bytes, members, ..Default::default()
        });
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::drivepool::DiskExtent;

    fn volume(disks: &[u32], total_bytes: u64) -> VolumeSummary {
        VolumeSummary {
            letters: vec!["Z:".into()], total_bytes,
            extents: disks.iter().map(|&disk_number| DiskExtent { disk_number, length: 1000 }).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_striped_volume_has_the_size_of_its_disks() {
        let mut z = volume(&[5, 4], 8_001_299_771_392);
        z.striped = true;
        z.free_bytes = 123;
        for e in &mut z.extents {
            e.length = 4_000_649_887_744;
        }
        assert_eq!(groups(&[z], &[]), [PoolTopology {
            layout: Some(Layout::Raid0), letters: "Z:".into(), members: vec![4, 5],
            capacity: 8_001_299_771_392, free: 123, ..Default::default()
        }]);
    }

    #[test]
    fn distinguishes_mirror_parity_and_span() {
        let groups = groups(&[volume(&[1, 2], 995), volume(&[1, 2, 3], 1999), volume(&[5, 4, 5], 2990)], &[]);
        assert_eq!(groups[0].layout, Some(Layout::Raid1));
        assert_eq!(groups[1].layout, Some(Layout::Raid5));
        assert_eq!(groups[2].layout, Some(Layout::Spanned));
        assert_eq!(groups[2].members, [4, 5]);
    }

    #[test]
    fn excludes_single_disk_unlettered_and_covefs() {
        let mut hidden = volume(&[4, 5], 2000);
        hidden.letters.clear();
        let mut pool = volume(&[6, 7], 2000);
        pool.fs_name = "CoveFS".into();
        assert!(groups(&[hidden, pool, volume(&[4, 4], 2000)], &[]).is_empty());
    }
}
