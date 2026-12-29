//! The device lists of the Bluetooth page: one entry per device, and what is being done to it (pure, tested).

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dev {
    pub id: String,
    pub also: Vec<String>, // the other half of a device that Windows lists twice (classic and Low Energy)
    pub name: String,
    pub mac: String,
    pub container_id: Option<u128>,
    pub connected: bool,
}

/// What runs for a device right now; its row says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    Pairing,
    Connecting,
    Disconnecting,
    Removing,
}

/// The search for devices in range, and whether its list is unfolded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Search {
    #[default]
    Folded,
    Running,
    Stopped, // before its end: a pairing began, or the window was minimized
    Ended,
}

pub(super) fn low_energy(id: &str) -> bool {
    id.starts_with("BluetoothLE#")
}

impl Dev {
    fn same_device(&self, o: &Self) -> bool {
        self.id == o.id || !self.mac.is_empty() && self.mac == o.mac || self.container_id.is_some() && self.container_id == o.container_id
    }
}

/// Adds `d`, or joins it to the entry of the same device. The classic half gives the id and the name: audio needs it, and
/// the id must stay the same between two reads.
pub fn merge(list: &mut Vec<Dev>, mut d: Dev) {
    let Some(o) = list.iter_mut().find(|o| o.same_device(&d)) else {
        list.push(d);
        return;
    };
    if low_energy(&o.id) && !low_energy(&d.id) {
        std::mem::swap(o, &mut d);
    }
    o.connected |= d.connected;
    o.container_id = o.container_id.or(d.container_id);
    for id in std::iter::once(d.id).chain(d.also) {
        if id != o.id && !o.also.contains(&id) {
            o.also.push(id);
        }
    }
}

/// The devices found that are not paired yet.
pub fn unpaired<'a>(nearby: &'a [Dev], paired: &'a [Dev]) -> impl Iterator<Item = &'a Dev> {
    nearby.iter().filter(|d| !paired.iter().any(|p| p.same_device(d) || p.also.contains(&d.id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(id: &str, mac: &str, cid: Option<u128>) -> Dev {
        Dev { id: id.into(), name: id.into(), mac: mac.into(), container_id: cid, ..Dev::default() }
    }

    #[test]
    fn both_halves_of_a_device_are_one_entry_with_the_classic_id() {
        let (classic, le) = (dev("Bluetooth#a", "A", None), Dev { connected: true, ..dev("BluetoothLE#a", "A", None) });
        for order in [[classic.clone(), le.clone()], [le, classic]] {
            let mut l = vec![];
            order.into_iter().for_each(|d| merge(&mut l, d));
            assert_eq!(l.len(), 1);
            assert_eq!((l[0].id.as_str(), l[0].name.as_str(), l[0].connected), ("Bluetooth#a", "Bluetooth#a", true));
            assert_eq!(l[0].also, ["BluetoothLE#a"]);
        }
    }

    #[test]
    fn a_random_address_is_joined_by_its_container() {
        let mut l = vec![dev("Bluetooth#a", "A", Some(1))];
        merge(&mut l, dev("BluetoothLE#x", "X", Some(1)));
        merge(&mut l, dev("BluetoothLE#y", "Y", Some(2)));
        assert_eq!(l.len(), 2);
    }

    #[test]
    fn unknown_addresses_and_containers_join_nothing() {
        let mut l = vec![dev("Bluetooth#a", "", None)];
        merge(&mut l, dev("Bluetooth#b", "", None));
        merge(&mut l, dev("Bluetooth#b", "", None));
        assert_eq!(l.len(), 2);
        assert!(l[1].also.is_empty());
    }

    #[test]
    fn dual_mode_devices_keep_one_connected_row_without_merging_names() {
        let mouse = |id: &str, mac: &str, connected| Dev { name: "Mouse".into(), connected, ..dev(id, mac, None) };
        let mut l = vec![];
        for d in [mouse("Bluetooth#a", "A", false), mouse("BluetoothLE#a", "A", true), mouse("b", "", false), mouse("b", "", false), mouse("c", "", false)] {
            merge(&mut l, d);
        }
        assert_eq!(l.iter().map(|d| (d.id.as_str(), d.connected)).collect::<Vec<_>>(), [("Bluetooth#a", true), ("b", false), ("c", false)]);
    }

    #[test]
    fn a_paired_device_is_not_offered_again() {
        let paired = [Dev { also: vec!["BluetoothLE#a".into()], ..dev("Bluetooth#a", "A", None) }];
        let nearby = [dev("BluetoothLE#a", "", None), dev("BluetoothLE#z", "A", None), dev("Bluetooth#b", "B", None), dev("Bluetooth#c", "", None)];
        assert_eq!(unpaired(&nearby, &paired).map(|d| d.id.as_str()).collect::<Vec<_>>(), ["Bluetooth#b", "Bluetooth#c"]);
    }
}
