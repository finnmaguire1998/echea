//! Which pair of the sound device's outputs a track or the metronome plays on, in words. 0 is
//! Main, where everything else plays.

use fq_model::TrackInfo;
use fq_platform::outputs::OutputDevice;
use fq_ui::menu::MenuItem;

/// Stands below Main when there is nothing else to choose.
pub const NO_MORE: &str = "This sound output has no others";
/// The same, while the output only stands in for one that was unplugged.
pub const STANDS_IN: &str = "Choose this sound output to use its others";

/// Such as "3 and 4", as they are numbered on a sound interface.
pub fn name(output: u8) -> String {
    match u32::from(output) * 2 {
        0 => "Main".into(),
        before => format!("{} and {}", before + 1, before + 2),
    }
}

/// The same for where there is little room, such as "3–4".
pub fn short_name(output: u8) -> String {
    match u32::from(output) * 2 {
        0 => name(0),
        before => format!("{}–{}", before + 1, before + 2),
    }
}

/// How many pairs a device has after the first.
pub fn more_pairs(device: &OutputDevice) -> u8 {
    let more = (device.channels / 2).saturating_sub(1);
    u8::try_from(more).map_or(TrackInfo::OUTPUTS - 1, |more| {
        more.min(TrackInfo::OUTPUTS - 1)
    })
}

/// A list where the place of each item is its pair. What is chosen has a tick, even if the
/// device does not have it now. Each starts with `before`. `why` says why there is only Main.
pub fn items(before: &str, chosen: u8, more: u8, why: &str) -> Vec<MenuItem> {
    let item = |output| {
        let item = MenuItem::new(format!("{before}{}", name(output)));
        item.ticked(output == chosen)
    };
    let mut items: Vec<_> = (0..=more).map(item).collect();
    if chosen > more {
        let missing = format!("{before}{} (not connected)", name(chosen));
        items.push(MenuItem::new(missing).ticked(true).disabled());
    }
    if more == 0 {
        items.push(MenuItem::new(why).disabled());
    }
    items
}

#[cfg(test)]
mod tests {
    use fq_platform::outputs::OutputId;

    use super::*;

    #[test]
    fn a_device_has_as_many_as_it_has_whole_pairs() {
        for (channels, more) in [(0, 0), (1, 0), (2, 0), (3, 0), (4, 1), (7, 2), (8, 3)] {
            let device = |channels| OutputDevice {
                id: OutputId("a".into()),
                name: "A".into(),
                channels,
            };
            assert_eq!(more_pairs(&device(channels)), more);
            assert_eq!(more_pairs(&device(2_000)), TrackInfo::OUTPUTS - 1);
        }
    }

    #[test]
    fn the_list_has_every_pair_and_says_why_there_is_only_main() {
        let item = MenuItem::new;
        let main = || item("Main").ticked(true);
        assert_eq!(items("", 0, 0, NO_MORE), [main(), item(NO_MORE).disabled()]);
        assert_eq!(
            items("", 0, 2, NO_MORE),
            [main(), item("3 and 4"), item("5 and 6")]
        );
        let missing = item("To 5 and 6 (not connected)").ticked(true).disabled();
        let expected = [item("To Main"), item("To 3 and 4"), missing];
        assert_eq!(items("To ", 2, 1, NO_MORE), expected);
    }
}
