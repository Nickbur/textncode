//! The title of a window, put together the way VS Code does it: from a
//! pattern with variables (spec 2.1).

/// What the variables stand for; an empty one takes its separator along.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Parts {
    /// `${folderName}`
    pub folder: String,
    /// `${activeEditorShort}`: the name of the file.
    pub short: String,
    /// `${activeEditorMedium}`: its path in the folder.
    pub medium: String,
    /// `${activeEditorLong}`: the whole path.
    pub long: String,
}

pub(super) fn title(pattern: &str, parts: &Parts) -> String {
    let mut out = String::new();
    let mut rest = pattern;
    // The first part takes the text before it along, every other one only
    // when it stands behind one that says something.
    let (mut first, mut says) = (true, true);
    while let Some((before, after)) = rest.split_once("${")
        && let Some((name, after)) = after.split_once('}')
    {
        let value = match name {
            "folderName" | "rootName" => parts.folder.as_str(),
            "activeEditorShort" => &parts.short,
            "activeEditorMedium" => &parts.medium,
            "activeEditorLong" => &parts.long,
            "appName" => crate::config::PRODUCT_NAME,
            _ => "",
        };
        says = !value.is_empty();
        if says {
            if first || !out.is_empty() {
                out.push_str(before);
            }
            out.push_str(value);
        }
        first = false;
        rest = after;
    }
    if says {
        out.push_str(rest);
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATTERN: &str =
        "${folderName}: ${activeEditorShort} | ${activeEditorMedium} - ${appName}";

    fn parts() -> Parts {
        Parts {
            folder: "projects".into(),
            short: "a.rs".into(),
            medium: "src/a.rs".into(),
            long: "C:/projects/src/a.rs".into(),
        }
    }

    #[test]
    fn variables_are_filled_in() {
        assert_eq!(
            title(PATTERN, &parts()),
            "projects: a.rs | src/a.rs - text\\ncode"
        );
        assert_eq!(
            title("${activeEditorLong}", &parts()),
            "C:/projects/src/a.rs"
        );
        assert_eq!(title("[${folderName}]", &parts()), "[projects]");
    }

    #[test]
    fn what_is_empty_takes_its_separator_along() {
        assert_eq!(title(PATTERN, &Parts::default()), "text\\ncode");
        let file = Parts {
            short: "Untitled-1".into(),
            ..Parts::default()
        };
        assert_eq!(title(PATTERN, &file), "Untitled-1 - text\\ncode");
        let folder = Parts {
            folder: "projects".into(),
            ..Parts::default()
        };
        assert_eq!(title(PATTERN, &folder), "projects - text\\ncode");
    }

    #[test]
    fn a_broken_pattern_does_no_harm() {
        assert_eq!(title("plain", &parts()), "plain");
        assert_eq!(title("${klingon} ${folderName", &parts()), "");
        assert_eq!(title("", &parts()), "");
    }
}
