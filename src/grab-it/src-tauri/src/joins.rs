use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::{
    library::{LibraryResult, media_in, media_root},
    recording_editor::{EDITS_SUFFIX, edits_path, edits_saved, read_edits, write_edits},
};

fn source_of(video: &Path) -> Option<(&Path, String)> {
    let root = media_root(video);
    let name = video.file_name()?.to_str()?;
    let parent = video.parent()?;
    let source = if parent == root {
        name.to_owned()
    } else {
        format!("{}/{name}", parent.file_name()?.to_str()?)
    };
    Some((root, source))
}

fn each_source(value: &mut Value, visit: &mut impl FnMut(&mut String)) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|item| each_source(item, visit)),
        Value::Object(fields) => {
            for (key, field) in fields.iter_mut() {
                match field {
                    Value::String(source) if key == "source" => visit(source),
                    _ => each_source(field, visit),
                }
            }
        }
        _ => {}
    }
}

fn sidecars(root: &Path) -> LibraryResult<Vec<PathBuf>> {
    media_in(root, |path| {
        path.file_name()
            .is_some_and(|name| name.to_string_lossy().ends_with(EDITS_SUFFIX))
    })
}

fn sources_in(sidecar: &Path) -> io::Result<HashSet<String>> {
    let bytes = match fs::read(sidecar) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(HashSet::new()),
        Err(err) => return Err(err),
    };
    Ok(match serde_json::from_slice::<Value>(&bytes) {
        Ok(edits) => sources_of(edits),
        Err(err) => {
            eprintln!("Grab-it: could not parse {}: {err}", sidecar.display());
            HashSet::new()
        }
    })
}

pub(crate) fn sources_of(mut edits: Value) -> HashSet<String> {
    let mut sources = HashSet::new();
    each_source(&mut edits, &mut |source| {
        sources.insert(source.clone());
    });
    sources
}

pub(crate) fn sources_saved(video: &Path) -> HashSet<String> {
    sources_in(&edits_path(video)).unwrap_or_default()
}

pub(crate) fn source_beside(editing: &Path, video: &Path) -> Option<String> {
    let (editing_root, _) = source_of(editing)?;
    let (root, source) = source_of(video)?;
    (editing_root == root).then_some(source)
}

pub(crate) fn uses(editing: &Path, video: &Path) -> bool {
    source_beside(editing, video).is_some_and(|source| sources_saved(editing).contains(&source))
}

pub(crate) fn rename_in(video: &Path, from: &Path, to: &Path) {
    let (Some((_, from)), Some((_, to))) = (source_of(from), source_of(to)) else {
        return;
    };
    if let Err(err) = replace_source(video, &from, &to) {
        eprintln!("Grab-it: could not name {to} in the edits: {err}");
    }
}

fn replace_source(video: &Path, from: &str, to: &str) -> Result<(), String> {
    let used = sources_in(&edits_path(video)).map_err(|err| err.to_string())?;
    if !used.contains(from) {
        return Ok(());
    }
    let Some(mut edits) = read_edits(video)? else {
        return Ok(());
    };
    each_source(&mut edits, &mut |source| {
        if source == from {
            to.clone_into(source);
        }
    });
    write_edits(video, &edits)
}

pub(crate) fn rename_everywhere(from: &Path, to: &Path) {
    let found = match sidecars(media_root(to)) {
        Ok(found) => found,
        Err(err) => {
            eprintln!(
                "Grab-it: could not look for recordings joined with {}: {err}",
                to.display()
            );
            vec![edits_path(to)]
        }
    };
    for sidecar in found {
        let name = sidecar
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let stem = name.strip_suffix(EDITS_SUFFIX).unwrap_or(&name);
        rename_in(&sidecar.with_file_name(format!("{stem}.mp4")), from, to);
    }
}

#[derive(Default)]
pub(crate) struct Joined {
    saved: u64,
    roots: HashMap<PathBuf, HashSet<String>>,
}

impl Joined {
    pub(crate) fn holds(&mut self, video: &Path) -> bool {
        self.look_for(video).unwrap_or_else(|err| {
            eprintln!(
                "Grab-it: could not tell whether {} is part of another recording: {err}",
                video.display()
            );
            true
        })
    }

    fn look_for(&mut self, video: &Path) -> LibraryResult<bool> {
        let Some((root, source)) = source_of(video) else {
            return Ok(false);
        };
        let saved = edits_saved();
        if saved != self.saved {
            self.roots.clear();
            self.saved = saved;
        }
        if !self.roots.contains_key(root) {
            let mut used = HashSet::new();
            for sidecar in sidecars(root)? {
                used.extend(sources_in(&sidecar)?);
            }
            self.roots.insert(root.to_owned(), used);
        }
        Ok(self.roots[root].contains(&source))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn clip(id: &str, source: &str) -> Value {
        json!({ "id": id, "source": source, "startMs": 0, "endMs": 900 })
    }

    #[test]
    fn a_new_name_reaches_clips_tracks_zooms_and_cues_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let month = dir.path().join("2026-03");
        fs::create_dir(&month).unwrap();
        let own = dir.path().join("own.mp4");
        let edits = |name: &str| {
            json!({
                "version": 6,
                "tracks": [{ "id": "video-1", "clips": [clip("a", name), clip("b", "b.mp4")] }],
                "clips": [clip("c", name)],
                "zooms": [{ "id": "z", "source": name }, { "id": "own" }],
                "captions": { "cues": [{
                    "id": "q", "source": name, "text": "2026-03/b.mp4", "startMs": 0, "endMs": 5,
                }] },
                "later": { "kept": true },
            })
        };
        write_edits(&own, &edits("2026-03/b.mp4")).unwrap();
        rename_everywhere(&month.join("b.mp4"), &month.join("new.mp4"));
        assert_eq!(read_edits(&own).unwrap(), Some(edits("2026-03/new.mp4")));
    }

    #[test]
    fn edits_from_a_newer_version_are_never_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join("own.mp4");
        let newer = json!({ "version": 99, "clips": [clip("a", "b.mp4")] }).to_string();
        fs::write(edits_path(&own), &newer).unwrap();
        let used = dir.path().join("b.mp4");
        rename_everywhere(&used, &dir.path().join("new.mp4"));
        assert_eq!(fs::read_to_string(edits_path(&own)).unwrap(), newer);
        assert!(Joined::default().holds(&used), "it still counts as used");
    }

    #[test]
    fn edits_saved_later_are_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let used = dir.path().join("b.mp4");
        let mut joined = Joined::default();
        assert!(!joined.holds(&used));
        let own = dir.path().join("own.mp4");
        write_edits(
            &own,
            &json!({ "version": 2, "clips": [clip("a", "b.mp4")] }),
        )
        .unwrap();
        assert!(joined.holds(&used));
        assert!(uses(&own, &used));
        assert!(!uses(&own, &dir.path().join("other.mp4")));
    }
}
