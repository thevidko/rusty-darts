//! Vosk implementation of [`SpeechRecognizer`], loading `libvosk.so` at run
//! time with `libloading` so the app still starts (keyboard only) when the
//! library or model is missing. There is no link-time dependency on Vosk.
//!
//! # Result shapes (observed with libvosk 0.3.45, `vosk-model-small-en-us-0.15`)
//!
//! With `vosk_recognizer_set_words(1)` and `max_alternatives = 0`, a word list
//! with per-word confidence:
//!
//! ```json
//! {
//!   "result" : [{ "conf" : 1.000000, "end" : 15.272750, "start" : 14.942750, "word" : "double" },
//!               { "conf" : 1.000000, "end" : 15.962750, "start" : 15.272750, "word" : "sixteen" }],
//!   "text" : "double sixteen"
//! }
//! ```
//!
//! With `max_alternatives > 0` the per-word `conf` disappears; each
//! alternative has one lattice score for the whole hypothesis (not a
//! probability). With a restricted grammar the list usually has a single
//! entry; competitors appear only when the audio is ambiguous:
//!
//! ```json
//! {
//!   "alternatives" : [
//!     { "confidence" : 90.784386,
//!       "result" : [{ "end" : 4.050000, "start" : 3.480000, "word" : "fourteen" }],
//!       "text" : "fourteen" },
//!     { "confidence" : 89.783401,
//!       "result" : [{ "end" : 4.050000, "start" : 3.480000, "word" : "forty" }],
//!       "text" : "forty" }]
//! }
//! ```
//!
//! Speech outside the grammar comes back as the word `[unk]` (with `conf`
//! 1.0); silence as empty text, which [`VoskRecognizer`] reports as no
//! result.
//!
//! # Confidence
//!
//! [`crate::decision::confidence`] uses per-word confidence. Vosk's `conf` is
//! the word's lattice posterior, so it equals the softmax of the n-best
//! scores: for the noisy "fourteen" above, words mode gave `conf` 0.73 and
//! the alternatives' softmax is `1 / (1 + e^(89.78 - 90.78))` = 0.73. Vosk
//! cannot return both shapes for one utterance, so [`VoskOptions`] chooses:
//!
//! - [`ConfidenceMode::Words`] (default): per-word `conf` goes into
//!   [`Word::confidence`]; [`Recognition::alternatives`] holds only the best
//!   hypothesis, scored by its mean word confidence.
//! - [`ConfidenceMode::Alternatives`]: the n-best list goes into
//!   [`Recognition::alternatives`] with Vosk's scores (useful to see *what*
//!   the competitor was, e.g. a -teen/-ty partner), and every word of the
//!   best hypothesis gets the best hypothesis' softmax posterior. For a
//!   single-word phrase that is the same number as words mode; for a
//!   multi-word phrase it is one value for the whole phrase.
//!
//! Word times are kept in both modes.
//!
//! # Grammar changes
//!
//! `vosk_recognizer_set_grm` only works with lookahead models (those with
//! `graph/HCLr.fst` and `graph/Gr.fst`, such as the small and `-lgraph`
//! English models), not with precompiled `HCLG.fst` graphs. Vosk's source
//! logs a Kaldi error (which throws, and would abort through the C ABI) when
//! the grammar of a running utterance is changed; we do not test that path.
//! [`VoskModel::load`] therefore detects the model kind and
//! [`VoskRecognizer::new`] refuses models without grammar support, and
//! [`SpeechRecognizer::set_grammar`] resets the recognizer (dropping any
//! partial utterance) before switching.
//!
//! # Word times
//!
//! Vosk reports word times relative to the audio fed since the recognizer
//! was *created*: they accumulate across utterances and
//! `vosk_recognizer_reset` does not restart them (observed with 0.3.45).
//! This wrapper counts the samples it feeds and rebases word times onto the
//! last reset, as [`Word`] documents; see [`VoskRecognizer::samples_fed`].

use std::ffi::{CStr, CString, c_char, c_float, c_int, c_short, c_void};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::Arc;

use anyhow::{Context, bail};
use libloading::Library;
use serde::Deserialize;

use crate::SAMPLE_RATE;
use crate::recognizer::{Hypothesis, Recognition, SpeechRecognizer, Word};

/// Default location of `libvosk.so`, relative to the workspace root.
pub const DEFAULT_LIB_PATH: &str = "models/vosk-linux-x86_64-0.3.45/libvosk.so";
/// Default model directory (small English model), relative to the workspace
/// root.
pub const DEFAULT_MODEL_DIR: &str = "models/vosk-model-small-en-us-0.15";
/// The larger English model with a lookahead graph (supports grammars).
pub const LGRAPH_MODEL_DIR: &str = "models/vosk-model-en-us-0.22-lgraph";

/// File names of the Vosk library on this platform, most likely first.
/// The official Windows build is `libvosk.dll` (MinGW), next to
/// `libgcc_s_seh-1.dll`, `libstdc++-6.dll` and `libwinpthread-1.dll`.
#[cfg(windows)]
pub const LIB_FILE_NAMES: &[&str] = &["libvosk.dll", "vosk.dll"];
#[cfg(target_os = "macos")]
pub const LIB_FILE_NAMES: &[&str] = &["libvosk.dylib"];
#[cfg(not(any(windows, target_os = "macos")))]
pub const LIB_FILE_NAMES: &[&str] = &["libvosk.so"];

/// Opaque `VoskModel *`.
type ModelPtr = *mut c_void;
/// Opaque `VoskRecognizer *`.
type RecognizerPtr = *mut c_void;

/// The C functions we use, resolved from `libvosk.so`. Signatures follow
/// `vosk_api.h` of Vosk 0.3.45.
struct Api {
    set_log_level: unsafe extern "C" fn(c_int),
    model_new: unsafe extern "C" fn(*const c_char) -> ModelPtr,
    model_free: unsafe extern "C" fn(ModelPtr),
    model_find_word: unsafe extern "C" fn(ModelPtr, *const c_char) -> c_int,
    recognizer_new_grm: unsafe extern "C" fn(ModelPtr, c_float, *const c_char) -> RecognizerPtr,
    recognizer_set_grm: unsafe extern "C" fn(RecognizerPtr, *const c_char),
    recognizer_set_words: unsafe extern "C" fn(RecognizerPtr, c_int),
    recognizer_set_max_alternatives: unsafe extern "C" fn(RecognizerPtr, c_int),
    recognizer_accept_waveform_s:
        unsafe extern "C" fn(RecognizerPtr, *const c_short, c_int) -> c_int,
    recognizer_result: unsafe extern "C" fn(RecognizerPtr) -> *const c_char,
    recognizer_final_result: unsafe extern "C" fn(RecognizerPtr) -> *const c_char,
    recognizer_reset: unsafe extern "C" fn(RecognizerPtr),
    recognizer_free: unsafe extern "C" fn(RecognizerPtr),
    /// Keeps the function pointers above valid. Declared last so it is
    /// dropped after everything else in this struct.
    _lib: Library,
}

impl Api {
    fn load(path: &Path) -> anyhow::Result<Self> {
        // SAFETY: loading a shared library runs its initialisers. libvosk's
        // initialisers are those of a normal C++ library (Kaldi, OpenFst)
        // and have no preconditions on the caller.
        let lib = unsafe { open_library(path) }
            .with_context(|| format!("cannot load the Vosk library {}", path.display()))?;

        macro_rules! sym {
            ($name:literal) => {{
                // SAFETY: the type we request is the exact C signature from
                // vosk_api.h 0.3.45 for this symbol. The function pointer is
                // copied out of the `Symbol` and stored next to `lib` in
                // `Api`, which keeps the library loaded while it is used.
                let symbol = unsafe { lib.get(concat!($name, "\0").as_bytes()) }
                    .with_context(|| format!("{} lacks the symbol {}", path.display(), $name))?;
                *symbol
            }};
        }

        Ok(Self {
            set_log_level: sym!("vosk_set_log_level"),
            model_new: sym!("vosk_model_new"),
            model_free: sym!("vosk_model_free"),
            model_find_word: sym!("vosk_model_find_word"),
            recognizer_new_grm: sym!("vosk_recognizer_new_grm"),
            recognizer_set_grm: sym!("vosk_recognizer_set_grm"),
            recognizer_set_words: sym!("vosk_recognizer_set_words"),
            recognizer_set_max_alternatives: sym!("vosk_recognizer_set_max_alternatives"),
            recognizer_accept_waveform_s: sym!("vosk_recognizer_accept_waveform_s"),
            recognizer_result: sym!("vosk_recognizer_result"),
            recognizer_final_result: sym!("vosk_recognizer_final_result"),
            recognizer_reset: sym!("vosk_recognizer_reset"),
            recognizer_free: sym!("vosk_recognizer_free"),
            _lib: lib,
        })
    }
}

/// Owns one `VoskModel *` and the library it came from.
struct ModelInner {
    api: Api,
    ptr: NonNull<c_void>,
    dir: PathBuf,
    supports_grammar: bool,
}

// SAFETY: vosk_api.h: "Model stores all the data required for recognition;
// it contains static data and can be shared across processing threads."
// After construction we only call vosk_model_find_word (a read-only symbol
// table lookup) and, in Drop, vosk_model_free (reference-counted inside
// Vosk; recognizers hold their own reference). The function pointers in
// `Api` are plain code addresses and `Library` is Send + Sync.
unsafe impl Send for ModelInner {}
// SAFETY: see above; all shared access is read-only.
unsafe impl Sync for ModelInner {}

impl Drop for ModelInner {
    fn drop(&mut self) {
        // SAFETY: `ptr` came from vosk_model_new, is non-null and is freed
        // exactly once, here. Recognizers created from it keep their own
        // reference inside Vosk and an `Arc` to this struct.
        unsafe { (self.api.model_free)(self.ptr.as_ptr()) }
    }
}

/// Kaldi endpointing: how much trailing silence ends an utterance, in
/// seconds. Rule 2 applies when the decoder is confidently in a final state
/// of the grammar, rule 3 when it is less sure, rule 4 always. The models'
/// own values are 0.5 / 0.75 / 1.0 (small) and 0.5 / 1.0 / 2.0 (lgraph).
///
/// Shorter values answer sooner but may cut a phrase spoken with a pause
/// ("one hundred … and forty" heard as "one hundred").
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Endpoint {
    pub rule2: f32,
    pub rule3: f32,
    pub rule4: f32,
}

impl Endpoint {
    /// Rewrites the endpoint lines of a Kaldi `model.conf`.
    fn apply_to_conf(&self, conf: &str) -> String {
        let rules = [(2, self.rule2), (3, self.rule3), (4, self.rule4)];
        let mut out: Vec<String> = conf
            .lines()
            .filter(|line| {
                !rules.iter().any(|(n, _)| {
                    line.trim_start()
                        .starts_with(&format!("--endpoint.rule{n}.min-trailing-silence="))
                })
            })
            .map(str::to_string)
            .collect();
        for (n, secs) in rules {
            out.push(format!("--endpoint.rule{n}.min-trailing-silence={secs}"));
        }
        out.join("\n") + "\n"
    }
}

/// Options for [`VoskModel::load_with`].
#[derive(Debug, Clone, PartialEq)]
pub struct ModelOptions {
    /// Vosk's process-wide log level; below 0 is silent.
    pub log_level: i32,
    /// Endpoint rules to use instead of the model's own. Vosk 0.3.45 has no
    /// API for them, so the model is loaded through a temporary directory
    /// that links to the model's files and holds a rewritten
    /// `conf/model.conf`. The model directory itself is never modified.
    pub endpoint: Option<Endpoint>,
}

impl Default for ModelOptions {
    fn default() -> Self {
        Self {
            log_level: -1,
            endpoint: None,
        }
    }
}

/// A temporary model directory: symlinks to every model file except
/// `conf/model.conf`, which is rewritten. Removed on drop.
struct Overlay {
    dir: PathBuf,
}

impl Overlay {
    fn create(model_dir: &Path, endpoint: &Endpoint) -> anyhow::Result<Self> {
        let model_dir = model_dir
            .canonicalize()
            .with_context(|| format!("cannot resolve {}", model_dir.display()))?;
        let conf_path = model_dir.join("conf").join("model.conf");
        let conf = std::fs::read_to_string(&conf_path)
            .with_context(|| format!("cannot read {}", conf_path.display()))?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("darts-vosk-model-{}-{stamp}", std::process::id()));
        let overlay = Self { dir };
        overlay.populate(&model_dir, &endpoint.apply_to_conf(&conf))?;
        Ok(overlay)
    }

    fn populate(&self, model_dir: &Path, conf: &str) -> anyhow::Result<()> {
        let conf_dir = self.dir.join("conf");
        std::fs::create_dir_all(&conf_dir)
            .with_context(|| format!("cannot create {}", conf_dir.display()))?;
        link_entries(model_dir, &self.dir, "conf")?;
        link_entries(&model_dir.join("conf"), &conf_dir, "model.conf")?;
        std::fs::write(conf_dir.join("model.conf"), conf)
            .context("cannot write the endpoint configuration")?;
        Ok(())
    }
}

/// Links every entry of `from` into `to`, except `skip`.
fn link_entries(from: &Path, to: &Path, skip: &str) -> anyhow::Result<()> {
    let entries =
        std::fs::read_dir(from).with_context(|| format!("cannot list {}", from.display()))?;
    for entry in entries {
        let entry = entry.with_context(|| format!("cannot list {}", from.display()))?;
        if entry.file_name() == skip {
            continue;
        }
        let target = to.join(entry.file_name());
        link_entry(&entry.path(), &target)
            .with_context(|| format!("cannot link {}", target.display()))?;
    }
    Ok(())
}

/// A symlink on Unix.
#[cfg(unix)]
fn link_entry(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(src, dst)
}

/// Windows needs a privilege (or developer mode) for symlinks, so folders
/// are recreated and files hard-linked, falling back to a copy when the
/// temp folder is on another volume.
#[cfg(not(unix))]
fn link_entry(src: &Path, dst: &Path) -> std::io::Result<()> {
    if src.is_dir() {
        std::fs::create_dir_all(dst)?;
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            link_entry(&entry.path(), &dst.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::hard_link(src, dst).or_else(|_| std::fs::copy(src, dst).map(|_| ()))
    }
}

/// Opens the library. On Windows the DLL's own folder is searched for its
/// dependencies (the MinGW runtime DLLs shipped beside `libvosk.dll`).
///
/// # Safety
/// Loading a library runs its initialisers; see [`Api::load`].
unsafe fn open_library(path: &Path) -> Result<Library, libloading::Error> {
    #[cfg(windows)]
    {
        use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library as WinLibrary};
        let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        // SAFETY: forwarded from the caller.
        unsafe { WinLibrary::load_with_flags(absolute, LOAD_WITH_ALTERED_SEARCH_PATH) }
            .map(Library::from)
    }
    #[cfg(not(windows))]
    {
        // SAFETY: forwarded from the caller.
        unsafe { Library::new(path) }
    }
}

/// The bytes Vosk gets as a path. Vosk opens files with narrow C strings:
/// UTF-8 on Linux. The Windows build interprets them in the ANSI code page,
/// so a non-ASCII path (a user name with diacritics) is replaced by its
/// 8.3 short form when Windows has one.
fn native_path_bytes(path: &Path) -> Vec<u8> {
    #[cfg(windows)]
    {
        if let Some(short) = path
            .to_str()
            .filter(|s| !s.is_ascii())
            .and_then(|_| short_path(path))
        {
            return short.into_bytes();
        }
    }
    path.as_os_str().as_encoded_bytes().to_vec()
}

/// `GetShortPathNameW`, if it gives a pure ASCII path.
#[cfg(windows)]
fn short_path(path: &Path) -> Option<String> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetShortPathNameW(long: *const u16, short: *mut u16, len: u32) -> u32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut buf = vec![0u16; 1024];
    // SAFETY: `wide` is NUL-terminated; `buf` has the length passed.
    let n = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    if n == 0 || n as usize >= buf.len() {
        return None;
    }
    let short = std::ffi::OsString::from_wide(&buf[..n as usize]);
    short.into_string().ok().filter(|s| s.is_ascii())
}

impl Drop for Overlay {
    fn drop(&mut self) {
        // Removes the links and the rewritten conf, never the model files.
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A loaded Vosk model. Cheap to clone and share between recognizers and
/// threads.
#[derive(Clone)]
pub struct VoskModel {
    inner: Arc<ModelInner>,
}

impl std::fmt::Debug for VoskModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoskModel")
            .field("dir", &self.inner.dir)
            .field("supports_grammar", &self.inner.supports_grammar)
            .finish()
    }
}

impl VoskModel {
    /// Loads `libvosk.so` from `lib_path` (a file, or a directory containing
    /// it) and the model directory `model_dir`. Vosk's log output is
    /// silenced.
    pub fn load(lib_path: &Path, model_dir: &Path) -> anyhow::Result<Self> {
        Self::load_with(lib_path, model_dir, &ModelOptions::default())
    }

    /// Like [`VoskModel::load`] with an explicit Vosk log level: below 0
    /// hides info messages, 0 is Vosk's default, above 0 is more verbose.
    /// The level is process-wide.
    pub fn load_with_log_level(
        lib_path: &Path,
        model_dir: &Path,
        log_level: i32,
    ) -> anyhow::Result<Self> {
        Self::load_with(
            lib_path,
            model_dir,
            &ModelOptions {
                log_level,
                endpoint: None,
            },
        )
    }

    /// Loads the library and model with explicit [`ModelOptions`].
    pub fn load_with(
        lib_path: &Path,
        model_dir: &Path,
        options: &ModelOptions,
    ) -> anyhow::Result<Self> {
        let lib_file = if lib_path.is_dir() {
            LIB_FILE_NAMES
                .iter()
                .map(|n| lib_path.join(n))
                .find(|p| p.is_file())
                .unwrap_or_else(|| lib_path.join(LIB_FILE_NAMES[0]))
        } else {
            lib_path.to_path_buf()
        };
        if !model_dir.is_dir() {
            bail!(
                "the Vosk model directory {} does not exist",
                model_dir.display()
            );
        }
        let api = Api::load(&lib_file)?;
        // SAFETY: vosk_set_log_level takes any int and only sets a global.
        unsafe { (api.set_log_level)(options.log_level) };

        let overlay = match &options.endpoint {
            Some(endpoint) => Some(Overlay::create(model_dir, endpoint)?),
            None => None,
        };
        let load_dir = overlay.as_ref().map_or(model_dir, |o| o.dir.as_path());
        let c_dir = CString::new(native_path_bytes(load_dir))
            .context("the model path contains a NUL byte")?;
        // SAFETY: `c_dir` is a valid NUL-terminated string that outlives the
        // call; vosk_model_new returns NULL on failure, checked below.
        let ptr = unsafe { (api.model_new)(c_dir.as_ptr()) };
        // Vosk has read everything it needs; the overlay can go.
        drop(overlay);
        let ptr = NonNull::new(ptr)
            .with_context(|| format!("Vosk could not load the model {}", model_dir.display()))?;
        let graph = model_dir.join("graph");
        let supports_grammar = graph.join("HCLr.fst").is_file() && graph.join("Gr.fst").is_file();
        Ok(Self {
            inner: Arc::new(ModelInner {
                api,
                ptr,
                dir: model_dir.to_path_buf(),
                supports_grammar,
            }),
        })
    }

    /// Returns true if the model's vocabulary contains `word`.
    pub fn knows_word(&self, word: &str) -> bool {
        let Ok(c_word) = CString::new(word) else {
            return false;
        };
        // SAFETY: the model pointer is valid while `inner` lives; `c_word`
        // is NUL-terminated and outlives the call. The function only reads.
        let id =
            unsafe { (self.inner.api.model_find_word)(self.inner.ptr.as_ptr(), c_word.as_ptr()) };
        id >= 0
    }

    /// The words from `words` the model does not know.
    pub fn missing_words(&self, words: &[&str]) -> Vec<String> {
        words
            .iter()
            .filter(|w| !self.knows_word(w))
            .map(|w| (*w).to_string())
            .collect()
    }

    /// True for lookahead models, which accept a runtime phrase list.
    pub fn supports_grammar(&self) -> bool {
        self.inner.supports_grammar
    }

    /// The model directory.
    pub fn dir(&self) -> &Path {
        &self.inner.dir
    }
}

/// How the recognizer reports confidence; see the module documentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConfidenceMode {
    /// Per-word confidence from Vosk; no n-best list.
    #[default]
    Words,
    /// N-best list with Vosk's hypothesis scores; word confidence is the
    /// best hypothesis' softmax posterior over the list.
    Alternatives,
}

/// Settings for a Vosk recognizer.
#[derive(Debug, Clone)]
pub struct VoskOptions {
    /// Size of the n-best list in [`ConfidenceMode::Alternatives`]; ignored
    /// in [`ConfidenceMode::Words`].
    pub max_alternatives: u32,
    /// What kind of confidence to report.
    pub mode: ConfidenceMode,
}

impl Default for VoskOptions {
    fn default() -> Self {
        Self {
            max_alternatives: 3,
            mode: ConfidenceMode::Words,
        }
    }
}

/// A streaming Vosk recognizer restricted to a phrase list.
pub struct VoskRecognizer {
    model: Arc<ModelInner>,
    ptr: NonNull<c_void>,
    mode: ConfidenceMode,
    /// The grammar JSON currently set, to skip redundant switches.
    grammar_json: String,
    /// Samples fed since creation. Vosk's own word times count from here:
    /// `vosk_recognizer_reset` does not restart its clock.
    total_fed: u64,
    /// `total_fed` at the last reset; word times are rebased onto it.
    origin: u64,
    last_json: Option<String>,
}

// SAFETY: vosk_api.h: "Each recognizer usually runs in own thread". A
// recognizer has no thread affinity; it must just not be used from two
// threads at once, which `&mut self` on every call into it guarantees (the
// type is deliberately not Sync). The model it uses is Send + Sync.
unsafe impl Send for VoskRecognizer {}

impl Drop for VoskRecognizer {
    fn drop(&mut self) {
        // SAFETY: `ptr` came from vosk_recognizer_new_grm, is non-null and
        // is freed exactly once, here, while `model` keeps the library
        // loaded.
        unsafe { (self.model.api.recognizer_free)(self.ptr.as_ptr()) }
    }
}

/// The grammar as Vosk wants it: a JSON array of phrases plus `[unk]`.
fn grammar_json(phrases: &[String]) -> String {
    let mut all: Vec<&str> = phrases.iter().map(String::as_str).collect();
    if !all.contains(&"[unk]") {
        all.push("[unk]");
    }
    // Serialising a Vec<&str> cannot fail.
    serde_json::to_string(&all).unwrap_or_else(|_| "[\"[unk]\"]".to_string())
}

impl VoskRecognizer {
    /// Creates a recognizer that hears only `[unk]` until
    /// [`SpeechRecognizer::set_grammar`] is called.
    pub fn new(model: &VoskModel, options: VoskOptions) -> anyhow::Result<Self> {
        Self::with_grammar(model, options, &[])
    }

    /// Creates a recognizer restricted to `phrases` (plus `[unk]`).
    pub fn with_grammar(
        model: &VoskModel,
        options: VoskOptions,
        phrases: &[String],
    ) -> anyhow::Result<Self> {
        if !model.supports_grammar() {
            bail!(
                "the Vosk model {} has no lookahead graph (graph/HCLr.fst, graph/Gr.fst), \
                 so it cannot be restricted to a phrase list",
                model.dir().display()
            );
        }
        let inner = Arc::clone(&model.inner);
        let json = grammar_json(phrases);
        let c_json = CString::new(json.as_str()).context("grammar contains a NUL byte")?;
        // SAFETY: the model pointer is valid while `inner` lives and the
        // grammar string is NUL-terminated and outlives the call. NULL means
        // failure and is checked below.
        let ptr = unsafe {
            (inner.api.recognizer_new_grm)(
                inner.ptr.as_ptr(),
                SAMPLE_RATE as c_float,
                c_json.as_ptr(),
            )
        };
        let ptr = NonNull::new(ptr).context("Vosk could not create a recognizer")?;
        let alternatives = match options.mode {
            ConfidenceMode::Words => 0,
            ConfidenceMode::Alternatives => options.max_alternatives.max(1),
        };
        let alternatives = c_int::try_from(alternatives).unwrap_or(c_int::MAX);
        // SAFETY: `ptr` is a fresh, valid recognizer; these setters only
        // store flags.
        unsafe {
            (inner.api.recognizer_set_words)(ptr.as_ptr(), 1);
            (inner.api.recognizer_set_max_alternatives)(ptr.as_ptr(), alternatives);
        }
        Ok(Self {
            model: inner,
            ptr,
            mode: options.mode,
            grammar_json: json,
            total_fed: 0,
            origin: 0,
            last_json: None,
        })
    }

    /// Samples fed since creation or the last reset. Word times in results
    /// are measured from the same origin, so
    /// `samples_fed() as f32 / 16000.0 - recognition.speech_end()` is the
    /// audio that followed the end of speech before the result came.
    pub fn samples_fed(&self) -> u64 {
        self.total_fed - self.origin
    }

    /// How this recognizer reports confidence.
    pub fn mode(&self) -> ConfidenceMode {
        self.mode
    }

    /// The raw JSON of the last result, for diagnostics.
    pub fn last_raw_json(&self) -> Option<&str> {
        self.last_json.as_deref()
    }

    /// Parses a result string returned by Vosk and remembers it.
    fn take_result(&mut self, raw: *const c_char) -> anyhow::Result<Option<Recognition>> {
        if raw.is_null() {
            bail!("Vosk returned no result");
        }
        // SAFETY: Vosk returns a NUL-terminated string owned by the
        // recognizer, valid until the next call on it; we copy it at once.
        let json = unsafe { CStr::from_ptr(raw) }
            .to_string_lossy()
            .into_owned();
        let mut parsed = parse_result(&json);
        self.last_json = Some(json);
        let offset = self.origin as f64 / f64::from(SAMPLE_RATE);
        if let Ok(Some(r)) = &mut parsed {
            for w in &mut r.words {
                w.start = (f64::from(w.start) - offset).max(0.0) as f32;
                w.end = (f64::from(w.end) - offset).max(0.0) as f32;
            }
        }
        parsed
    }
}

impl SpeechRecognizer for VoskRecognizer {
    fn set_grammar(&mut self, phrases: &[String]) -> anyhow::Result<()> {
        let json = grammar_json(phrases);
        if json == self.grammar_json {
            return Ok(());
        }
        let c_json = CString::new(json.as_str()).context("grammar contains a NUL byte")?;
        // Kaldi refuses (throws) to change the graph of a running utterance,
        // so end it first.
        self.reset();
        // SAFETY: valid recognizer, not mid-utterance after the reset;
        // NUL-terminated grammar that outlives the call. The model supports
        // grammars (checked at construction).
        unsafe { (self.model.api.recognizer_set_grm)(self.ptr.as_ptr(), c_json.as_ptr()) };
        self.grammar_json = json;
        Ok(())
    }

    fn accept(&mut self, samples: &[i16]) -> anyhow::Result<Option<Recognition>> {
        let mut result = None;
        // Vosk takes an int length; feed huge buffers in pieces.
        for chunk in samples.chunks(1 << 20) {
            let len = c_int::try_from(chunk.len()).unwrap_or(c_int::MAX);
            // SAFETY: `chunk` is a valid slice of `len` i16 values (C short)
            // that outlives the call; the recognizer is valid and used by
            // one thread only (`&mut self`).
            let status = unsafe {
                (self.model.api.recognizer_accept_waveform_s)(
                    self.ptr.as_ptr(),
                    chunk.as_ptr(),
                    len,
                )
            };
            self.total_fed += chunk.len() as u64;
            match status {
                0 => {}
                1 => {
                    // SAFETY: valid recognizer; the string is copied at once.
                    let raw = unsafe { (self.model.api.recognizer_result)(self.ptr.as_ptr()) };
                    if let Some(r) = self.take_result(raw)? {
                        result = Some(r);
                    }
                }
                _ => bail!("Vosk failed to process audio"),
            }
        }
        Ok(result)
    }

    fn flush(&mut self) -> anyhow::Result<Option<Recognition>> {
        // SAFETY: valid recognizer; the string is copied at once.
        let raw = unsafe { (self.model.api.recognizer_final_result)(self.ptr.as_ptr()) };
        self.take_result(raw)
    }

    fn reset(&mut self) {
        // SAFETY: valid recognizer; reset has no preconditions.
        unsafe { (self.model.api.recognizer_reset)(self.ptr.as_ptr()) };
        self.origin = self.total_fed;
    }

    fn missing_words(&self, words: &[&str]) -> Vec<String> {
        VoskModel {
            inner: Arc::clone(&self.model),
        }
        .missing_words(words)
    }
}

#[derive(Debug, Deserialize)]
struct RawWord {
    word: String,
    #[serde(default)]
    conf: Option<f32>,
    #[serde(default)]
    start: f32,
    #[serde(default)]
    end: f32,
}

#[derive(Debug, Deserialize)]
struct RawAlternative {
    #[serde(default)]
    text: String,
    #[serde(default)]
    confidence: f32,
    #[serde(default)]
    result: Vec<RawWord>,
}

#[derive(Debug, Deserialize)]
struct RawResult {
    #[serde(default)]
    text: String,
    #[serde(default)]
    result: Vec<RawWord>,
    #[serde(default)]
    alternatives: Vec<RawAlternative>,
}

/// Maps a Vosk result JSON onto a [`Recognition`]. Returns `None` when
/// nothing was heard (empty text).
fn parse_result(json: &str) -> anyhow::Result<Option<Recognition>> {
    let raw: RawResult =
        serde_json::from_str(json).with_context(|| format!("unexpected Vosk result: {json}"))?;
    let recognition = if raw.alternatives.is_empty() {
        let words: Vec<Word> = raw
            .result
            .into_iter()
            .map(|w| Word {
                confidence: w.conf.unwrap_or(0.0),
                word: w.word,
                start: w.start,
                end: w.end,
            })
            .collect();
        let text = crate::phrases::normalize(&raw.text);
        let alternatives = if text.is_empty() {
            Vec::new()
        } else {
            let score = if words.is_empty() {
                0.0
            } else {
                words.iter().map(|w| w.confidence).sum::<f32>() / words.len() as f32
            };
            vec![Hypothesis {
                text: text.clone(),
                score,
            }]
        };
        Recognition {
            text,
            words,
            alternatives,
        }
    } else {
        let posterior = softmax_first(raw.alternatives.iter().map(|a| a.confidence));
        let alternatives: Vec<Hypothesis> = raw
            .alternatives
            .iter()
            .map(|a| Hypothesis {
                text: crate::phrases::normalize(&a.text),
                score: a.confidence,
            })
            .collect();
        let best = raw.alternatives.into_iter().next();
        let (text, words) = match best {
            Some(best) => (
                crate::phrases::normalize(&best.text),
                best.result
                    .into_iter()
                    .map(|w| Word {
                        confidence: w.conf.unwrap_or(posterior),
                        word: w.word,
                        start: w.start,
                        end: w.end,
                    })
                    .collect(),
            ),
            None => (String::new(), Vec::new()),
        };
        Recognition {
            text,
            words,
            alternatives,
        }
    };
    if recognition.text.is_empty() {
        Ok(None)
    } else {
        Ok(Some(recognition))
    }
}

/// Softmax probability of the first score among `scores`; 1.0 for a single
/// or empty list.
fn softmax_first(scores: impl Iterator<Item = f32>) -> f32 {
    let scores: Vec<f32> = scores.collect();
    let Some(&first) = scores.first() else {
        return 1.0;
    };
    let max = scores.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let sum: f32 = scores.iter().map(|s| (s - max).exp()).sum();
    if sum > 0.0 && sum.is_finite() {
        (first - max).exp() / sum
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_mode_result() {
        let json = r#"{
          "result" : [{"conf":1.0,"end":1.11,"start":0.87,"word":"one"},
                      {"conf":0.62,"end":1.53,"start":1.11,"word":"forty"}],
          "text" : "one forty"
        }"#;
        let r = parse_result(json).unwrap().unwrap();
        assert_eq!(r.text, "one forty");
        assert_eq!(r.words.len(), 2);
        assert_eq!(r.words[1].word, "forty");
        assert!((r.words[1].confidence - 0.62).abs() < 1e-6);
        assert!((r.speech_end().unwrap() - 1.53).abs() < 1e-6);
        assert_eq!(r.min_word_confidence(), Some(0.62));
        assert_eq!(r.alternatives.len(), 1);
        assert!((r.alternatives[0].score - 0.81).abs() < 1e-6);
    }

    #[test]
    fn silence_is_nothing() {
        assert_eq!(parse_result(r#"{"text":""}"#).unwrap(), None);
        let alt = r#"{"alternatives":[{"text":"","confidence":0.0}]}"#;
        assert_eq!(parse_result(alt).unwrap(), None);
    }

    #[test]
    fn unknown_speech_is_kept_as_unk() {
        let json =
            r#"{"result":[{"conf":1.0,"end":0.9,"start":0.3,"word":"[unk]"}],"text":"[unk]"}"#;
        let r = parse_result(json).unwrap().unwrap();
        assert_eq!(r.text, "[unk]");
    }

    #[test]
    fn alternatives_mode_result() {
        let json = r#"{"alternatives":[
            {"confidence":300.0,"result":[{"end":1.0,"start":0.5,"word":"sixty"}],"text":"sixty"},
            {"confidence":299.0,"result":[{"end":1.0,"start":0.5,"word":"sixteen"}],"text":"sixteen"}
        ]}"#;
        let r = parse_result(json).unwrap().unwrap();
        assert_eq!(r.text, "sixty");
        assert_eq!(r.alternatives.len(), 2);
        assert_eq!(r.alternatives[1].text, "sixteen");
        assert_eq!(r.alternatives[0].score, 300.0);
        // softmax of (300, 299) for the first: 1 / (1 + e^-1)
        let expected = 1.0 / (1.0 + (-1.0f32).exp());
        assert!((r.words[0].confidence - expected).abs() < 1e-5);
    }

    #[test]
    fn single_alternative_is_certain() {
        let json = r#"{"alternatives":[{"confidence":12.0,"result":[{"end":1.0,"start":0.5,"word":"bust"}],"text":"bust"}]}"#;
        let r = parse_result(json).unwrap().unwrap();
        assert_eq!(r.min_word_confidence(), Some(1.0));
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(parse_result("not json").is_err());
    }

    #[test]
    fn grammar_always_has_unk_once() {
        assert_eq!(grammar_json(&[]), r#"["[unk]"]"#);
        assert_eq!(
            grammar_json(&["sixty".into(), "[unk]".into()]),
            r#"["sixty","[unk]"]"#
        );
        assert_eq!(
            grammar_json(&["one forty".into()]),
            r#"["one forty","[unk]"]"#
        );
    }

    #[test]
    fn endpoint_rules_replace_the_models_own() {
        let conf = "--beam=10.0\n--endpoint.rule2.min-trailing-silence=0.5\n\
                    --endpoint.rule3.min-trailing-silence=0.75\n";
        let e = Endpoint {
            rule2: 0.25,
            rule3: 0.4,
            rule4: 0.6,
        };
        assert_eq!(
            e.apply_to_conf(conf),
            "--beam=10.0\n\
             --endpoint.rule2.min-trailing-silence=0.25\n\
             --endpoint.rule3.min-trailing-silence=0.4\n\
             --endpoint.rule4.min-trailing-silence=0.6\n"
        );
    }

    #[test]
    fn overlay_links_model_and_rewrites_conf() {
        let base =
            std::env::temp_dir().join(format!("darts-vosk-overlay-test-{}", std::process::id()));
        let model = base.join("model");
        std::fs::create_dir_all(model.join("conf")).unwrap();
        std::fs::create_dir_all(model.join("am")).unwrap();
        std::fs::write(model.join("am/final.mdl"), "x").unwrap();
        std::fs::write(model.join("conf/mfcc.conf"), "--use-energy=false\n").unwrap();
        std::fs::write(
            model.join("conf/model.conf"),
            "--endpoint.rule2.min-trailing-silence=0.5\n",
        )
        .unwrap();
        let e = Endpoint {
            rule2: 0.2,
            rule3: 0.3,
            rule4: 0.4,
        };
        let overlay = Overlay::create(&model, &e).unwrap();
        assert_eq!(
            std::fs::read_to_string(overlay.dir.join("am/final.mdl")).unwrap(),
            "x"
        );
        assert!(overlay.dir.join("conf/mfcc.conf").exists());
        let conf = std::fs::read_to_string(overlay.dir.join("conf/model.conf")).unwrap();
        assert!(conf.contains("rule2.min-trailing-silence=0.2"));
        assert!(!conf.contains("=0.5"));
        let dir = overlay.dir.clone();
        drop(overlay);
        assert!(!dir.exists());
        assert!(model.join("am/final.mdl").exists(), "model untouched");
        assert!(
            std::fs::read_to_string(model.join("conf/model.conf"))
                .unwrap()
                .contains("=0.5")
        );
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn missing_library_is_an_error_not_a_panic() {
        let dir = std::env::temp_dir();
        let err = VoskModel::load(Path::new("/nonexistent/libvosk.so"), &dir).unwrap_err();
        assert!(err.to_string().contains("Vosk"), "{err}");
        let err = VoskModel::load(&dir, Path::new("/nonexistent/model")).unwrap_err();
        assert!(err.to_string().contains("model"), "{err}");
    }
}
