//! What the About window says. This knows nothing about Apple's code, so all of it can be
//! tested anywhere.

use fq_platform::about_window::About;

const WEBSITE: &str = "https://finnmaguire1998.github.io/echea/";
const CODE: &str = "https://github.com/finnmaguire1998/echea";

/// For a build of this version, from this commit. The commit is "unknown" if the code was
/// not in Git.
pub fn about(version: &str, commit: &str) -> About {
    let place = if commit == "unknown" { "main" } else { commit };
    let licences = format!("{CODE}/blob/{place}/THIRD-PARTY-LICENCES.md");
    let link = |name: &str, address: &str| (name.to_owned(), address.to_owned());
    About {
        name: "Echea".into(),
        version: version.into(),
        build: commit.into(),
        line: "A free, open source music studio for the Mac.".into(),
        links: vec![
            link("Website", WEBSITE),
            link("Source code", CODE),
            link("Licences", &licences),
        ],
        small_print: "Free software under the GNU General Public License, version 3 or \
                      later. It comes with no warranty."
            .into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_what_was_agreed() {
        let about = about("1.2.3", "abc1234");
        assert_eq!(about.name, "Echea");
        assert_eq!((&*about.version, &*about.build), ("1.2.3", "abc1234"));
        assert_eq!(about.line, "A free, open source music studio for the Mac.");
        assert_eq!(
            about.small_print,
            "Free software under the GNU General Public License, version 3 or later. It \
             comes with no warranty."
        );
    }

    #[test]
    fn the_links_go_to_the_website_the_code_and_this_builds_licences() {
        for (commit, place) in [("abc1234", "abc1234"), ("unknown", "main")] {
            let licences = format!(
                "https://github.com/finnmaguire1998/echea/blob/{place}/THIRD-PARTY-LICENCES.md"
            );
            let expected = [
                ("Website", "https://finnmaguire1998.github.io/echea/"),
                ("Source code", "https://github.com/finnmaguire1998/echea"),
                ("Licences", &licences),
            ];
            let links = about("1.2.3", commit).links;
            let links: Vec<_> = links.iter().map(|(name, to)| (&**name, &**to)).collect();
            assert_eq!(links, expected);
        }
    }

    #[test]
    fn finder_shows_the_same_small_print() {
        let info = include_str!("../../../packaging/macos/Info.plist");
        let small_print = about("1.2.3", "abc1234").small_print;
        assert!(info.contains(&format!("<string>{small_print}</string>")));
    }
}
