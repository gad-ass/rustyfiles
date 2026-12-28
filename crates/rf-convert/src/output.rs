//! Where converted files go and what they are called: beside their originals (what the converter always did), into a folder there,
//! or into one chosen folder; under a name made from the original's; with the original's date when that is asked for.
//!
//! WHY a folder can get the number (`frames (2)`) and not the files: a sequence converted a second time gave `shot_0001 (2).jpg`,
//! `shot_0002 (2).jpg`..., which no player or compositing program reads as a sequence. In a chosen folder, where other things are too,
//! a sequence whose names are taken gets a folder of its own there (`shot`, then `shot (2)`).
//!
//! Nothing is ever replaced: whatever the folder and the name, a file is written with [`crate::write_new`]'s rule.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, ensure};

/// What stands for the original's name (without its extension) in [`Output::name`].
pub const NAME: &str = "{name}";

/// How the results of a conversion are put away. It is kept in the settings beside the options, so what a record does not name is
/// the usual.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Output {
    pub folder: Folder,
    /// The result's name without its extension, with [`NAME`] where the original's goes ("{name}_small").
    pub name: String,
    /// The result gets the original's modified date, so a folder sorted by date keeps its order.
    pub keep_date: bool,
}

impl Default for Output {
    fn default() -> Self {
        Self { folder: Folder::Same, name: NAME.to_string(), keep_date: false }
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Folder {
    /// The original's own.
    #[default]
    Same,
    /// A folder of this name in the original's. It is made when it is not there.
    Below(String),
    /// This folder (a full path), wherever the originals are.
    At(String),
}

/// Where one result goes. `folder` is made when it is not there.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub folder: PathBuf,
    /// The name to try first, with the extension.
    pub name: String,
    /// The modified date the file gets; `None`: now.
    pub date: Option<SystemTime>,
}

impl Place {
    /// Beside `source`, under its name.
    pub fn beside(source: &Path, ext: &str) -> anyhow::Result<Place> {
        Ok(Place { folder: folder_of(source)?.to_path_buf(), name: crate::target_name(source, ext), date: None })
    }

    /// Writes `bytes` there as a new file (see [`crate::write_new`]) and gives its path.
    pub fn write(&self, bytes: &[u8]) -> std::io::Result<PathBuf> {
        if !self.folder.as_os_str().is_empty() && !self.folder.is_dir() {
            std::fs::create_dir_all(&self.folder)?;
        }
        crate::write_dated(&self.folder, &self.name, bytes, self.date)
    }
}

/// The places of a whole batch, decided once before its first file: every file of a sequence has to go into the same folder.
#[derive(Debug)]
pub struct Places {
    ext: &'static str,
    name: String,
    keep_date: bool,
    /// The folder of the results for each folder there are originals in.
    folders: HashMap<PathBuf, PathBuf>,
    /// The folders of the sequences that did not fit into the chosen one, by where their frames are and what is before the digits.
    apart: BTreeMap<Shot, PathBuf>,
}

/// A sequence: the folder it is in, its frames' names without the digits at the end, and their extension.
type Shot = (PathBuf, String, String);

fn shot_of(file: &Path) -> anyhow::Result<Option<Shot>> {
    let stem = crate::stem_of(file);
    let shot = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    if shot.len() == stem.len() {
        return Ok(None);
    }
    Ok(Some((folder_of(file)?.to_path_buf(), shot.to_string(), crate::ext_of(file))))
}

impl Places {
    /// An `Err` says what of `output` cannot be used (it may come from a settings file edited by hand).
    pub fn new(sources: &[PathBuf], ext: &'static str, output: &Output) -> anyhow::Result<Places> {
        // (the original's name is one its system took, whatever is in it: only what is put around it is looked at)
        let name = if output.name.contains(NAME) { output.name.clone() } else { NAME.to_string() };
        ensure!(plain_name(&name.replace(NAME, "x")), "\"{name}\" cannot be a file's name");
        let mut places = Places { ext, name, keep_date: output.keep_date, folders: HashMap::new(), apart: BTreeMap::new() };
        let mut by_folder: BTreeMap<&Path, Vec<&Path>> = BTreeMap::new();
        for source in sources {
            by_folder.entry(folder_of(source)?).or_default().push(source);
        }
        for (from, files) in by_folder {
            let to = match &output.folder {
                Folder::Same => from.to_path_buf(),
                Folder::Below(name) => {
                    ensure!(plain_name(name), "\"{name}\" cannot be a folder's name");
                    if is_sequence(&files) { places.free_folder(from, name, &files, &HashSet::new()) } else { from.join(name) }
                }
                Folder::At(folder) => {
                    let folder = PathBuf::from(folder);
                    ensure!(folder.is_absolute(), "\"{}\" is not a folder's full path", folder.display());
                    folder
                }
            };
            places.folders.insert(from.to_path_buf(), to);
        }
        if let Folder::At(folder) = &output.folder {
            places.set_apart(sources, Path::new(folder))?;
        }
        Ok(places)
    }

    /// Finds the sequences whose names are taken in the chosen `folder`, by what is there or by others of the batch, and gives each a
    /// folder of its own in it. The files are written side by side, so whose names they are has to be settled here.
    fn set_apart(&mut self, sources: &[PathBuf], folder: &Path) -> anyhow::Result<()> {
        let mut shots: BTreeMap<Shot, Vec<&Path>> = BTreeMap::new();
        // the results' paths, in small letters: "Shot_1.jpg" and "shot_1.jpg" are one file on Windows
        let mut claimed: HashSet<String> = HashSet::new();
        for source in sources {
            match shot_of(source)? {
                Some(shot) => shots.entry(shot).or_default().push(source),
                None => {
                    claimed.insert(claim(folder, &self.name_of(source)));
                }
            }
        }
        // (one numbered file is no sequence. The single ones first: they can take a number of their own)
        let (shots, single): (Vec<_>, Vec<_>) = shots.into_iter().partition(|(_, files)| files.len() > 1);
        claimed.extend(single.iter().flat_map(|(_, files)| files).map(|f| claim(folder, &self.name_of(f))));
        for (shot, files) in shots {
            let names: Vec<String> = files.iter().map(|f| self.name_of(f)).collect();
            let mut to = folder.to_path_buf();
            if names.iter().any(|n| claimed.contains(&claim(folder, n)) || std::fs::symlink_metadata(folder.join(n)).is_ok()) {
                // ("shot_0001" is of "shot"; frames that are only digits are called as the folder they are in)
                let name = shot.1.trim_end_matches(['_', '-', '.', ' ']);
                let from = shot.0.file_name().map(|n| n.to_string_lossy().into_owned());
                let name = if name.is_empty() { from.unwrap_or_else(|| self.ext.to_string()) } else { name.to_string() };
                to = self.free_folder(folder, &name, &files, &claimed);
                self.apart.insert(shot, to.clone());
            }
            claimed.extend(names.iter().map(|n| claim(&to, n)));
        }
        Ok(())
    }

    /// Where the result of `source`, one of the batch, goes.
    pub fn of(&self, source: &Path) -> anyhow::Result<Place> {
        let apart = if self.apart.is_empty() { None } else { shot_of(source)?.and_then(|shot| self.apart.get(&shot)) };
        let folder = apart.or(self.folders.get(folder_of(source)?)).with_context(|| format!("{} is not of this batch", source.display()))?;
        // (a date that cannot be read, or set, is no reason not to convert)
        let date = if self.keep_date { std::fs::metadata(source).and_then(|m| m.modified()).ok() } else { None };
        Ok(Place { folder: folder.clone(), name: self.name_of(source), date })
    }

    /// The folders the results go into.
    pub fn folders(&self) -> impl Iterator<Item = &PathBuf> {
        self.folders.values().chain(self.apart.values())
    }

    /// The folders made in the chosen one for sequences whose names were taken there: the user did not ask for them, so they are told.
    pub fn own_folders(&self) -> impl Iterator<Item = &PathBuf> {
        self.apart.values()
    }

    fn name_of(&self, source: &Path) -> String {
        format!("{}.{}", self.name.replace(NAME, &crate::stem_of(source)), self.ext)
    }

    /// `name` in `from`, or `name (2)`, `name (3)`...: the first that holds none of the results of `files` yet. One that holds other
    /// files is taken as it is: a folder "preview" gathers several sequences. `claimed`: results of the batch that are not there yet.
    fn free_folder(&self, from: &Path, name: &str, files: &[&Path], claimed: &HashSet<String>) -> PathBuf {
        let names: Vec<String> = files.iter().map(|f| self.name_of(f)).collect();
        let free = |folder: &Path| {
            names.iter().all(|n| !claimed.contains(&claim(folder, n)))
                && match std::fs::symlink_metadata(folder) {
                    Err(_) => true,
                    Ok(_) => folder.is_dir() && names.iter().all(|n| std::fs::symlink_metadata(folder.join(n)).is_err()),
                }
        };
        let mut folder = from.join(name);
        let mut n = 2u32;
        while !free(&folder) {
            folder = from.join(format!("{name} ({n})"));
            n += 1;
        }
        folder
    }
}

/// A result's path as [`Places::set_apart`] compares them.
fn claim(folder: &Path, name: &str) -> String {
    folder.join(name).to_string_lossy().to_lowercase()
}

fn folder_of(source: &Path) -> anyhow::Result<&Path> {
    source.parent().with_context(|| format!("{} has no folder", source.display()))
}

/// Whether `name` is one name, not a way to another folder. The dialog refuses more (`rf_core::rename::validate`); this is what
/// keeps a name from a hand-edited settings file inside the folder it is said to be in.
fn plain_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!((parts.next(), parts.next()), (Some(Component::Normal(only)), None) if only == name) && !name.contains(['/', '\\', ':'])
}

/// Whether the files are the frames of sequences: each name ends in digits, and has another one beside it that differs only there.
fn is_sequence(files: &[&Path]) -> bool {
    let mut frames: BTreeMap<(String, String), usize> = BTreeMap::new();
    for file in files {
        let stem = crate::stem_of(file);
        let shot = stem.trim_end_matches(|c: char| c.is_ascii_digit());
        if shot.len() == stem.len() {
            return false;
        }
        *frames.entry((shot.to_string(), crate::ext_of(file))).or_default() += 1;
    }
    !frames.is_empty() && frames.values().all(|n| *n > 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str, files: &[&str]) -> (PathBuf, Vec<PathBuf>) {
        let d = std::env::temp_dir().join(format!("rf-convert-output-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let files: Vec<PathBuf> = files.iter().map(|f| d.join(f)).collect();
        for f in &files {
            std::fs::write(f, b"source").unwrap();
        }
        (d, files)
    }

    fn below(name: &str) -> Output {
        Output { folder: Folder::Below(name.into()), ..Default::default() }
    }

    /// Converts the batch as the converters do; the paths of the results.
    fn run(files: &[PathBuf], output: &Output) -> Vec<PathBuf> {
        let places = Places::new(files, "jpg", output).unwrap();
        files.iter().map(|f| places.of(f).unwrap().write(b"result").unwrap()).collect()
    }

    #[test]
    fn the_usual_output_is_beside_the_original_under_its_name() {
        let (d, files) = tmp("usual", &["a.b.png", "photo.png"]);
        let places = Places::new(&files, "jpg", &Output::default()).unwrap();
        for f in &files {
            assert_eq!(places.of(f).unwrap(), Place::beside(f, "jpg").unwrap());
        }
        assert_eq!(run(&files, &Output::default()), [d.join("a.b.jpg"), d.join("photo.jpg")]);
        // again: the files get the number, a sequence beside its original too
        assert_eq!(run(&files, &Output::default()), [d.join("a.b (2).jpg"), d.join("photo (2).jpg")]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_sequence_converted_again_goes_into_a_folder_of_its_own() {
        let (d, files) = tmp("again", &["shot_0001.exr", "shot_0002.exr", "shot_0003.exr"]);
        let names = ["shot_0001.jpg", "shot_0002.jpg", "shot_0003.jpg"];
        assert_eq!(run(&files, &below("preview")), names.map(|n| d.join("preview").join(n)));
        assert_eq!(run(&files, &below("preview")), names.map(|n| d.join("preview (2)").join(n)));
        // one frame of it there is enough: the rest would be read together with the old ones
        assert_eq!(run(&files[..2], &below("preview")), [d.join("preview (3)").join(names[0]), d.join("preview (3)").join(names[1])]);
        // another sequence, or the same one under another name, has its place in the first folder
        let small = Output { name: "{name}_small".into(), ..below("preview") };
        assert_eq!(run(&files[..2], &small), [d.join("preview").join("shot_0001_small.jpg"), d.join("preview").join("shot_0002_small.jpg")]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn single_pictures_get_the_number_themselves() {
        let (d, files) = tmp("single", &["cat.png", "dog.png", "img_0001.png"]);
        run(&files, &below("jpg"));
        assert_eq!(run(&files, &below("jpg")), ["cat (2).jpg", "dog (2).jpg", "img_0001 (2).jpg"].map(|n| d.join("jpg").join(n)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_with_the_folders_name_is_left_alone() {
        let (d, files) = tmp("file", &["a_1.png", "a_2.png"]);
        std::fs::write(d.join("small"), b"a file").unwrap();
        assert_eq!(run(&files, &below("small"))[0], d.join("small (2)").join("a_1.jpg"));
        assert_eq!(std::fs::read(d.join("small")).unwrap(), b"a file");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_chosen_folder_takes_the_files_of_every_folder() {
        let (d, _) = tmp("chosen", &[]);
        let files: Vec<PathBuf> = ["one", "two"]
            .iter()
            .map(|f| {
                std::fs::create_dir_all(d.join(f)).unwrap();
                let file = d.join(f).join("cover.png");
                std::fs::write(&file, b"source").unwrap();
                file
            })
            .collect();
        let to = d.join("out");
        let output = Output { folder: Folder::At(to.to_string_lossy().into_owned()), ..Default::default() };
        assert_eq!(run(&files, &output), [to.join("cover.jpg"), to.join("cover (2).jpg")]);
        let places = Places::new(&files, "jpg", &below("out")).unwrap();
        let mut folders: Vec<_> = places.folders().cloned().collect();
        folders.sort();
        assert_eq!(folders, [d.join("one").join("out"), d.join("two").join("out")], "a folder below is made in each");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `names` in the folders `from` of the test's folder, converted into its folder "out".
    fn into_chosen(d: &Path, from: &[&str], names: &[&str]) -> (Vec<PathBuf>, Vec<String>) {
        let files: Vec<PathBuf> = from.iter().flat_map(|f| names.iter().map(move |n| d.join(f).join(n))).collect();
        for f in &files {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, b"source").unwrap();
        }
        let to = d.join("out");
        let output = Output { folder: Folder::At(to.to_string_lossy().into_owned()), ..Default::default() };
        let places = Places::new(&files, "jpg", &output).unwrap();
        let told = places.own_folders().map(|p| p.strip_prefix(&to).unwrap().to_string_lossy().into_owned()).collect();
        // (the last one first: which file is written first must not matter)
        let mut made: Vec<PathBuf> = files.iter().rev().map(|f| places.of(f).unwrap().write(b"result").unwrap()).collect();
        made.reverse();
        (made.iter().map(|p| p.strip_prefix(&to).unwrap().to_path_buf()).collect(), told)
    }

    #[test]
    fn a_sequence_converted_again_into_a_chosen_folder_gets_a_folder_there() {
        let (d, _) = tmp("chosen-again", &[]);
        let names = ["shot_0001.exr", "shot_0002.exr"];
        let within = |f: &str| ["shot_0001.jpg", "shot_0002.jpg"].map(|n| Path::new(f).join(n)).to_vec();
        assert_eq!(into_chosen(&d, &["a"], &names), (within(""), vec![]));
        assert_eq!(into_chosen(&d, &["a"], &names), (within("shot"), vec!["shot".to_string()]));
        assert_eq!(into_chosen(&d, &["a"], &names), (within("shot (2)"), vec!["shot (2)".to_string()]));
        // frames that are only digits are called as their folder
        into_chosen(&d, &["take 3"], &["1.exr", "2.exr"]);
        assert_eq!(into_chosen(&d, &["take 3"], &["1.exr", "2.exr"]).1, ["take 3"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn sequences_of_the_same_names_do_not_mix_in_a_chosen_folder() {
        let (d, _) = tmp("chosen-two", &[]);
        let (made, told) = into_chosen(&d, &["a", "b", "c"], &["shot_1.exr", "shot_2.exr"]);
        let want = ["", "shot", "shot (2)"].iter().flat_map(|f| ["shot_1.jpg", "shot_2.jpg"].map(|n| Path::new(f).join(n))).collect::<Vec<_>>();
        assert_eq!(made, want);
        assert_eq!(told, ["shot", "shot (2)"]);
        let _ = std::fs::remove_dir_all(&d);
        // nor the same frames in two formats, with a single picture beside them
        let (d, _) = tmp("chosen-formats", &[]);
        let (made, told) = into_chosen(&d, &["a"], &["shot_1.exr", "shot_2.exr", "shot_1.png", "shot_2.png", "cover.png"]);
        assert_eq!(made, ["shot_1.jpg", "shot_2.jpg", "shot/shot_1.jpg", "shot/shot_2.jpg", "cover.jpg"].map(PathBuf::from));
        assert_eq!(told, ["shot"]);
        let _ = std::fs::remove_dir_all(&d);
        // a single picture keeps the name in the chosen folder, whichever is written first
        let (d, _) = tmp("chosen-single", &[]);
        std::fs::create_dir_all(d.join("b")).unwrap();
        let files = ["a/shot_1.exr", "a/shot_2.exr", "b/shot_1.exr"].map(|f| d.join(f));
        let output = Output { folder: Folder::At(d.join("out").to_string_lossy().into_owned()), ..Default::default() };
        let places = Places::new(&files, "jpg", &output).unwrap();
        assert_eq!(files.each_ref().map(|f| places.of(f).unwrap().folder), [d.join("out/shot"), d.join("out/shot"), d.join("out")]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_name_never_leads_out_of_its_folder() {
        let files = [PathBuf::from("a.png")];
        for bad in ["", ".", "..", "../x", "x/y", r"x\y", "/x", "C:", "C:x"] {
            assert!(Places::new(&files, "jpg", &below(bad)).is_err(), "{bad:?}");
        }
        for bad in ["../{name}", r"..\{name}", "{name}/x", "C:{name}"] {
            assert!(Places::new(&files, "jpg", &Output { name: bad.into(), ..Default::default() }).is_err(), "{bad:?}");
        }
        assert!(Places::new(&files, "jpg", &Output { folder: Folder::At("out".into()), ..Default::default() }).is_err());
        // a pattern without the original's name would give every file the same one
        let same = Places::new(&files, "jpg", &Output { name: "photo".into(), ..Default::default() }).unwrap();
        assert_eq!(same.of(&files[0]).unwrap().name, "a.jpg");
    }

    #[test]
    fn the_originals_date_is_kept_when_asked() {
        let (d, files) = tmp("date", &["old.png"]);
        let then = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_500_000_000);
        std::fs::File::options().write(true).open(&files[0]).unwrap().set_modified(then).unwrap();
        let date = |p: &Path| std::fs::metadata(p).unwrap().modified().unwrap();
        assert_eq!(date(&run(&files, &Output { keep_date: true, ..Default::default() })[0]), then);
        assert_ne!(date(&run(&files, &Output::default())[0]), then);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn frames_are_told_from_other_numbered_names() {
        let seq = |names: &[&str]| is_sequence(&names.iter().map(Path::new).collect::<Vec<_>>());
        assert!(seq(&["a_001.exr", "a_002.exr"]));
        assert!(seq(&["1.png", "2.png", "3.png"]));
        assert!(seq(&["a_1.exr", "a_2.exr", "b_1.exr", "b_2.exr"]), "two sequences at once");
        assert!(!seq(&["a_1.exr"]));
        assert!(!seq(&["a_1.exr", "b_1.exr"]));
        assert!(!seq(&["a_1.exr", "a_2.exr", "cover.exr"]));
        assert!(!seq(&["a_1.exr", "a_1.png"]), "one frame in two formats");
        assert!(!seq(&[]));
    }

    #[test]
    fn a_record_that_names_less_is_the_usual() {
        assert_eq!(serde_json::from_str::<Output>("{}").unwrap(), Output::default());
        let own = Output { folder: Folder::Below("small".into()), name: "{name}_small".into(), keep_date: true };
        assert_eq!(serde_json::from_str::<Output>(&serde_json::to_string(&own).unwrap()).unwrap(), own);
    }
}
