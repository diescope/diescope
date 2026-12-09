use super::*;
use std::path::{Path, PathBuf};

/// The CUDA 13 libcupti's file name.
const CUPTI_FILE: &str = "libcupti.so.13";

/// What libcupti loads, by bare name, when it first needs it. The loader would take the
/// first copy it finds (`LD_LIBRARY_PATH`, then the cache), which is another CUDA
/// release's wherever one is installed beside the libcupti chosen, and CUPTI then rejects
/// metric names the older copy doesn't know. So the copies beside the libcupti chosen are
/// loaded first, by full path, and the loader reuses them for those names.
const SIBLINGS: &[&str] = &["libnvperf_host.so", "libnvperf_target.so"];

/// Where a pip wheel puts the CUDA 13 libraries, under its install folder.
const WHEEL_LIB: &str = "nvidia/cu13/lib";

/// Where NVIDIA's redistributable archive puts them, under its top folder.
const ARCHIVE_LIB: &str = "lib";

/// The oldest CUPTI API version Diescope runs on: CUDA 13.3's. The structs it passes
/// are the 13.3.1 headers' (`cupti_sys.rs`, `CUPTI_API_VERSION` 130301), which CUPTI 13.0
/// rejects, so a machine with CUPTI 13.0 needs the 13.3 wheel. The API version is
/// major * 10000 + minor * 100 + patch.
pub(super) const MIN_CUPTI_API_VERSION: u32 = 130_300;

/// The CUDA release of each CUPTI API version before CUDA 13's format, from the version
/// history in `cupti_version.h`. A version not listed has no name here.
pub(super) const OLD_API_VERSIONS: &[(u32, &str)] = &[
    (19, "12.0"),
    (20, "12.2"),
    (21, "12.3"),
    (22, "12.4"),
    (23, "12.5"),
    (24, "12.6"),
    (26, "12.8"),
    (27, "12.9"),
    (28, "12.9 update 1"),
];

/// A CUPTI API version as people name it: the CUDA release ("12.8", "13.3"), or the raw
/// number where this has no name for it. From CUDA 13 the number is xxyyzz: major,
/// minor, and CUPTI's own update.
pub(super) fn api_version_text(v: u32) -> String {
    if v >= 100_000 {
        return format!("{}.{}", v / 10_000, v / 100 % 100);
    }
    match OLD_API_VERSIONS.iter().find(|(n, _)| *n == v) {
        Some((_, release)) => (*release).to_string(),
        None => v.to_string(),
    }
}

/// Stops with one line when the CUPTI that loaded is older than `MIN_CUPTI_API_VERSION`.
/// An old library otherwise loads, then fails later on a struct it rejects, without
/// saying why.
pub(super) fn check_cupti_version(loaded: u32, path: &str) -> Result<()> {
    if loaded >= MIN_CUPTI_API_VERSION {
        return Ok(());
    }
    bail!(
        "libcupti version {} loaded from {path}; Diescope needs {} or newer",
        api_version_text(loaded),
        api_version_text(MIN_CUPTI_API_VERSION)
    )
}

/// The loaded library's API version.
pub(super) fn cupti_api_version(cupti: &Cupti) -> Result<u32> {
    let mut version = 0u32;
    // SAFETY: `version` is a live local; the call writes one u32 to it.
    let rc = unsafe { (cupti.cuptiGetVersion)(&raw mut version) };
    check(cupti, rc, "cuptiGetVersion")?;
    Ok(version)
}

/// `dir`'s CUDA 13 toolkits, newest first: `cuda-13.4` before `cuda-13.3`.
fn toolkits(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<(u32, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let minor = name.strip_prefix("cuda-13.")?.parse().ok()?;
            Some((minor, e.path()))
        })
        .collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.into_iter().map(|(_, p)| p).collect()
}

/// The `site-packages` folders under `prefix` (`lib/python3.12/site-packages`).
fn site_packages(prefix: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(prefix.join("lib"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("python3"))
        .map(|e| e.path().join("site-packages"))
        .collect();
    found.sort();
    found
}

/// The home folder of `user`, from the passwd file's text: its sixth field.
fn home_in(passwd: &str, user: &str) -> Option<PathBuf> {
    passwd
        .lines()
        .map(|l| l.split(':').collect::<Vec<_>>())
        .find(|f| f.len() >= 6 && f[0] == user)
        .map(|f| PathBuf::from(f[5]))
}

/// The folders a CUDA 13 libcupti can be in beyond the loader's own search, in the order
/// they're tried: the toolkits (newest first), then the wheel that `diescope setup` tells
/// people to install, then the active virtual environment's and the user's Python packages.
/// Under `sudo` the home folder is root's, so the user who ran it (`SUDO_USER`, found in
/// `passwd`) gets the same folders.
pub(super) fn search_dirs(
    env: impl Fn(&str) -> Option<String>,
    usr_local: &Path,
    opt_cuda: &Path,
    passwd: &str,
) -> Vec<PathBuf> {
    let toolkit = |root: PathBuf| {
        [
            root.join("targets/x86_64-linux/lib"),
            root.join("extras/CUPTI/lib64"),
        ]
    };
    let mut dirs: Vec<PathBuf> = toolkits(usr_local).into_iter().flat_map(toolkit).collect();
    dirs.extend(toolkit(usr_local.join("cuda")));
    dirs.extend(toolkit(opt_cuda.to_path_buf()));
    let homes: Vec<PathBuf> = env("HOME")
        .map(PathBuf::from)
        .into_iter()
        .chain(env("SUDO_USER").and_then(|u| home_in(passwd, &u)))
        .collect();
    let data: Vec<PathBuf> = match env("XDG_DATA_HOME") {
        Some(d) => vec![PathBuf::from(d)],
        None => homes.iter().map(|h| h.join(".local/share")).collect(),
    };
    for data in data {
        let own = data.join("diescope/cupti");
        dirs.extend([own.join(ARCHIVE_LIB), own.join(WHEEL_LIB)]);
    }
    let venv = env("VIRTUAL_ENV").map(PathBuf::from);
    let user = homes.iter().map(|h| h.join(".local"));
    for prefix in venv.into_iter().chain(user) {
        dirs.extend(
            site_packages(&prefix)
                .into_iter()
                .map(|p| p.join(WHEEL_LIB)),
        );
    }
    dirs
}

/// What `DIESCOPE_CUPTI` names: the libcupti file itself, or a folder that holds one,
/// directly, as NVIDIA's archive's `lib`, or as a wheel's `nvidia/cu13/lib`. A folder with
/// none stands as written, so the error names what was asked for.
fn from_env_value(value: &str) -> String {
    let dir = Path::new(value);
    if dir.is_dir() {
        for found in [
            dir.join(CUPTI_FILE),
            dir.join(ARCHIVE_LIB).join(CUPTI_FILE),
            dir.join(WHEEL_LIB).join(CUPTI_FILE),
        ] {
            if found.is_file() {
                return found.to_string_lossy().into_owned();
            }
        }
    }
    value.to_string()
}

/// The names to try, in order: `DIESCOPE_CUPTI`; the versioned name, which the loader
/// looks for first on `LD_LIBRARY_PATH` (a wheel ships only that name, and a bare
/// `libcupti.so` would take ldconfig's, which may be older); the CUDA 13 libraries in
/// `search`, where they exist; and last the bare name, whose only use is to say which
/// older version is installed.
pub(super) fn cupti_candidates(from_env: Option<&str>, search: &[PathBuf]) -> Vec<String> {
    from_env
        .map(from_env_value)
        .into_iter()
        .chain([CUPTI_FILE.to_string()])
        .chain(
            search
                .iter()
                .map(|d| d.join(CUPTI_FILE))
                .filter(|p| p.is_file())
                .map(|p| p.to_string_lossy().into_owned()),
        )
        .chain(["libcupti.so".to_string()])
        .collect()
}

/// `dladdr`'s result, as glibc lays it out.
#[repr(C)]
pub(super) struct DlInfo {
    fname: *const c_char,
    fbase: *mut c_void,
    sname: *const c_char,
    saddr: *mut c_void,
}

extern "C" {
    fn dladdr(addr: *const c_void, info: *mut DlInfo) -> c_int;
}

/// The file `cuptiGetVersion` came from, which is the library whose version is checked,
/// or `candidate` when the loader can't say. A bare name given to `dlopen` doesn't say
/// which file it found.
pub(super) fn loaded_path(cupti: &Cupti, candidate: &str) -> String {
    let mut info = DlInfo {
        fname: ptr::null(),
        fbase: ptr::null_mut(),
        sname: ptr::null(),
        saddr: ptr::null_mut(),
    };
    // SAFETY: `info` is a live local the call fills; the address is a function pointer
    // into the loaded library, which `Cupti` keeps loaded.
    let found = unsafe { dladdr(cupti.cuptiGetVersion as *const c_void, &raw mut info) };
    if found == 0 || info.fname.is_null() {
        return candidate.to_string();
    }
    // SAFETY: on success `fname` points to a NUL-terminated path the loader owns for the
    // life of the library; it is copied here.
    unsafe { CStr::from_ptr(info.fname) }
        .to_string_lossy()
        .into_owned()
}

/// Loads each of `names` found in `dir`, by full path, and keeps them loaded for the life
/// of the process. How many loaded. A copy that won't load is left to the loader, as
/// before: CUPTI then says what it can't find.
pub(super) fn preload(dir: &Path, names: &[&str]) -> usize {
    use libloading::os::unix::{Library, RTLD_GLOBAL, RTLD_NOW};
    let mut loaded = 0;
    for name in names {
        let path = dir.join(name);
        if !path.is_file() {
            continue;
        }
        // SAFETY: loading a library runs its initializers, which have no preconditions;
        // these are NVIDIA's own CUPTI companions.
        if let Ok(lib) = unsafe { Library::open(Some(&path), RTLD_NOW | RTLD_GLOBAL) } {
            // Kept loaded: CUPTI finds it again by name, and unloading would drop it from
            // under CUPTI.
            std::mem::forget(lib);
            loaded += 1;
        }
    }
    loaded
}

/// What looking for a libcupti found, for `setup`.
pub(crate) enum Found {
    /// The library that would load: its CUDA release and file.
    Usable { release: String, file: String },
    /// A library loaded, but older than Diescope takes.
    TooOld { release: String, file: String },
    /// None loaded.
    Missing,
}

/// The libcupti that would load, by the same search and version check a run uses. Starts
/// nothing: no counters, no profiler.
pub(crate) fn probe() -> Found {
    match try_candidates(&candidates()) {
        Ok((cupti, file)) => Found::Usable {
            release: api_version_text(cupti_api_version(&cupti).unwrap_or(0)),
            file,
        },
        Err(Failure {
            too_old: Some((version, file)),
            ..
        }) => Found::TooOld {
            release: api_version_text(version),
            file,
        },
        Err(_) => Found::Missing,
    }
}

/// The CUDA release `min_version_text` names, as people say it: "13.3".
pub(crate) fn min_version_text() -> String {
    api_version_text(MIN_CUPTI_API_VERSION)
}

/// The candidates for this machine and environment.
fn candidates() -> Vec<String> {
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let search = search_dirs(
        |name| std::env::var(name).ok(),
        Path::new("/usr/local"),
        Path::new("/opt/cuda"),
        &passwd,
    );
    cupti_candidates(std::env::var(env::CUPTI).ok().as_deref(), &search)
}

pub(super) fn load_cupti() -> Result<Cupti> {
    try_candidates(&candidates())
        .map(|(cupti, _)| cupti)
        .map_err(|f| anyhow::anyhow!("{}", f.message()))
}

/// Why no candidate was a CUPTI new enough.
struct Failure {
    /// The first library that loaded but was too old: its API version and file.
    too_old: Option<(u32, String)>,
    /// `DIESCOPE_CUPTI` named the library that was too old, so no other was tried.
    explicit: bool,
    /// One line for each candidate that didn't do.
    errors: Vec<String>,
}

impl Failure {
    fn message(&self) -> String {
        match &self.too_old {
            Some((version, file)) => {
                let old = check_cupti_version(*version, file).unwrap_err();
                if self.explicit {
                    format!("{old} ({} names it)", env::CUPTI)
                } else {
                    too_old_message(&old, &self.errors)
                }
            }
            None => not_found_message(&self.errors),
        }
    }
}

/// The first of `candidates` that loads as a CUPTI new enough, with the file it came from.
/// A library that loads but is too old is passed over for a later candidate, so an old
/// toolkit on `LD_LIBRARY_PATH` doesn't hide a wheel; when none is new enough, the error
/// says which old version it found. `DIESCOPE_CUPTI` is the exception: it names a file on
/// purpose, so that file's version stands.
fn try_candidates(candidates: &[String]) -> Result<(Cupti, String), Failure> {
    let explicit = std::env::var_os(env::CUPTI).is_some_and(|v| !v.is_empty());
    let mut failure = Failure {
        too_old: None,
        explicit: false,
        errors: Vec::new(),
    };
    for (i, path) in candidates.iter().enumerate() {
        // SAFETY: loading libcupti runs its initializers, which have no preconditions.
        // `Cupti::new` resolves every symbol with the type from the CUDA 13 CUPTI headers
        // and fails if one is missing. The functions take versioned params structs (see
        // `params!`), which is how CUPTI keeps that ABI stable across releases.
        match unsafe { Cupti::new(path) } {
            Ok(lib) => {
                let file = loaded_path(&lib, path);
                // Before any CUPTI call, which is what loads the companions.
                if let Some(dir) = Path::new(&file).parent() {
                    preload(dir, SIBLINGS);
                }
                let version = match cupti_api_version(&lib) {
                    Ok(v) => v,
                    Err(e) => {
                        failure.errors.push(format!("{file}: {e:#}"));
                        continue;
                    }
                };
                match check_cupti_version(version, &file) {
                    Ok(()) => return Ok((lib, file)),
                    Err(e) => {
                        failure.errors.push(format!("{path}: {e}"));
                        failure.too_old.get_or_insert((version, file));
                        if i == 0 && explicit {
                            failure.explicit = true;
                            return Err(failure);
                        }
                    }
                }
            }
            Err(e) => failure
                .errors
                .push(format!("{path}: {}", crate::collect::load_error_text(&e))),
        }
    }
    Err(failure)
}

/// What to do about a CUPTI that's too old, with the paths tried after it.
fn too_old_message(old: &anyhow::Error, errors: &[String]) -> String {
    format!(
        "{old}. Install CUDA {min} or newer, or the nvidia-cuda-cupti package from PyPI \
         (`diescope setup` says how)\n  {}",
        errors.join("\n  "),
        min = api_version_text(MIN_CUPTI_API_VERSION)
    )
}

/// The first line says what to install and how to go on without it; the paths tried
/// follow, so a stranger can see where Diescope looked.
fn not_found_message(errors: &[String]) -> String {
    format!(
        "could not load libcupti. Diescope needs CUPTI {} or newer: install the CUDA toolkit \
         or the nvidia-cuda-cupti package from PyPI, or set DIESCOPE_CUPTI (`diescope setup` \
         says how)\n  {}",
        api_version_text(MIN_CUPTI_API_VERSION),
        errors.join("\n  ")
    )
}

/// CUPTI's profiler, initialized for the life of the process and shared by every sampler.
/// It can be initialized only once per process.
/// `cuptiProfilerDeInitialize` cannot be followed by another initialization in the same
/// process, so it is never deinitialized. The library is leaked with it, so it is never
/// unloaded either.
pub(super) static PROFILER: Mutex<Option<&'static Cupti>> = Mutex::new(None);

/// libcupti with the profiler initialized. A failure is retried on the next call.
pub(super) fn profiler() -> Result<&'static Cupti> {
    let mut slot = PROFILER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(c) = *slot {
        return Ok(c);
    }
    // CUPTI needs the CUDA driver initialized in this process.
    super::super::cuda::cuda()?;
    let cupti = load_cupti()?;
    let mut p = params!(CUpti_Profiler_Initialize_Params, pPriv);
    // SAFETY: `p` is a valid params struct for this function (`params!`), exclusively
    // borrowed for the call. Its only pointer, `pPriv`, is null as CUPTI requires.
    let rc = unsafe { (cupti.cuptiProfilerInitialize)(&raw mut p) };
    check(&cupti, rc, "cuptiProfilerInitialize")?;
    let c: &'static Cupti = Box::leak(Box::new(cupti));
    *slot = Some(c);
    Ok(c)
}

/// A failed CUPTI call, keeping its result code so callers can act on particular ones.
#[derive(Debug)]
pub(crate) struct CuptiError {
    pub(super) rc: CUptiResult,
    pub(super) message: String,
}

impl std::fmt::Display for CuptiError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CuptiError {}

impl CuptiError {
    /// For the replay, which turns recorded result codes back into errors.
    #[cfg(test)]
    pub(crate) fn new(rc: CUptiResult, message: String) -> Self {
        CuptiError { rc, message }
    }
}

/// Whether `e` is a CUPTI call that failed with `rc`.
pub(super) fn failed_with(e: &anyhow::Error, rc: CUptiResult) -> bool {
    e.downcast_ref::<CuptiError>().is_some_and(|c| c.rc == rc)
}

/// CUPTI's name for CUDA device `device`'s chip, for example "GB205". Initializes the
/// profiler if it isn't yet. A device left broken by a failed cleanup is refused first,
/// with the reason, as `PmSampler::new` would refuse it.
pub(crate) fn chip_name(device: usize) -> Result<String> {
    if let Some(why) = broken_reason(device) {
        bail!("{why}");
    }
    chip_name_with(profiler()?, device)
}

pub(super) fn chip_name_with(c: &Cupti, device: usize) -> Result<String> {
    let mut p = params!(CUpti_Device_GetChipName_Params, pChipName);
    p.deviceIndex = device;
    // SAFETY: no pointers set; CUPTI writes `pChipName`.
    unsafe {
        call(
            c,
            c.cuptiDeviceGetChipName,
            &mut p,
            "cuptiDeviceGetChipName",
        )?
    };
    if p.pChipName.is_null() {
        bail!("cuptiDeviceGetChipName returned no chip name");
    }
    // SAFETY: on success CUPTI points `pChipName` at a NUL-terminated string it owns.
    // It is copied here, before any other CUPTI call.
    Ok(unsafe { CStr::from_ptr(p.pChipName) }
        .to_string_lossy()
        .into_owned())
}

/// `Ok` on success, else a `CuptiError` naming `what` with CUPTI's text for `rc`.
pub(super) fn check(cupti: &Cupti, rc: CUptiResult, what: &str) -> Result<()> {
    if rc == CUptiResult::CUPTI_SUCCESS {
        return Ok(());
    }
    let mut msg: *const c_char = ptr::null();
    // SAFETY: `msg` is a live local; the call writes at most one pointer to it.
    let got = unsafe { (cupti.cuptiGetResultString)(rc, &raw mut msg) };
    let text = if got == CUptiResult::CUPTI_SUCCESS && !msg.is_null() {
        // SAFETY: on success CUPTI points `msg` at a NUL-terminated string in its own
        // static data. `cupti` borrows the loaded library, so it stays loaded while the
        // string is copied here.
        unsafe { CStr::from_ptr(msg) }
            .to_string_lossy()
            .into_owned()
    } else {
        "unknown error".to_string()
    };
    let message = error_message(rc, &text, what);
    Err(CuptiError { rc, message }.into())
}

/// The error for a failed CUPTI call `what` that returned `rc`, which CUPTI describes as
/// `text`. The causes a user can act on are said plainly, with CUPTI's own words kept.
pub(super) fn error_message(rc: CUptiResult, text: &str, what: &str) -> String {
    match rc {
        CUptiResult::CUPTI_ERROR_INSUFFICIENT_PRIVILEGES => format!(
            "{what}: {text}\nGPU counters are restricted to root. Run `diescope setup` for \
             the ways to open them: a module option, a capability for the binary, or sudo."
        ),
        // Only one client can hold a GPU's counters at a time.
        CUptiResult::CUPTI_ERROR_HARDWARE_BUSY => format!(
            "another client is using this GPU's counters (for example Nsight, DCGM, or \
             another diescope); try again when it's done ({what}: {text}, CUPTI error {})",
            rc.0
        ),
        // CUPTI allows one subscriber per process. Diescope initializes its profiler once
        // (`PROFILER`), so another subscriber in this process means a tool that injects
        // CUPTI started it, or setup ran twice.
        CUptiResult::CUPTI_ERROR_MULTIPLE_SUBSCRIBERS_NOT_SUPPORTED => format!(
            "CUPTI is already in use in this process (diescope was started under Nsight \
             Systems, Nsight Compute, or cuda-gdb, or CUPTI was set up twice) ({what}: \
             {text}, CUPTI error {})",
            rc.0
        ),
        _ => format!("{what}: {text} ({})", rc.0),
    }
}

/// Calls CUPTI function `f` with its params struct `p`, and checks the result.
///
/// # Safety
///
/// `f` must be the CUPTI function whose params type is `P`, and `p` must come from
/// `params!`. Every pointer set in `p` must be valid for whatever `f` reads or writes
/// through it, for the call and for as long after as CUPTI keeps it.
pub(super) unsafe fn call<P>(
    cupti: &Cupti,
    f: unsafe extern "C" fn(*mut P) -> CUptiResult,
    p: &mut P,
    what: &str,
) -> Result<()> {
    // SAFETY: `p` is an exclusive borrow, so a valid, aligned pointer to an initialized
    // `P` for the whole call. The rest is the caller's contract.
    let rc = unsafe { f(p) };
    check(cupti, rc, what)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A libcupti older than CUDA 13.3's stops the run with one line naming both versions;
    /// 13.3 and newer pass. An A10's CUPTI 12.8 reports API version 26.
    #[test]
    fn an_old_cupti_is_refused_in_one_line() {
        let msg = check_cupti_version(26, "/w/libcupti.so.12")
            .unwrap_err()
            .to_string();
        assert_eq!(
            msg,
            "libcupti version 12.8 loaded from /w/libcupti.so.12; Diescope needs 13.3 or newer"
        );
        let msg = check_cupti_version(130_001, "x").unwrap_err().to_string();
        assert!(
            msg.starts_with("libcupti version 13.0 loaded from x;"),
            "{msg}"
        );
        // A version with no name here prints as the number.
        assert!(check_cupti_version(25, "x")
            .unwrap_err()
            .to_string()
            .starts_with("libcupti version 25 loaded from x;"));
        assert!(check_cupti_version(130_300, "x").is_ok());
        assert!(check_cupti_version(130_301, "x").is_ok());
        assert!(check_cupti_version(130_401, "x").is_ok());
    }

    /// libloading 0.9 says only "dlopen failed" and keeps the file in the error's source;
    /// a bad `DIESCOPE_CUPTI` still names the file it tried.
    #[test]
    fn a_missing_library_is_named_in_the_load_error() {
        let path = "/nonexistent/libcupti.so.99";
        // SAFETY: the file doesn't exist, so nothing loads or runs.
        let e = unsafe { Cupti::new(path) }.err().expect("no such library");
        let text = crate::collect::load_error_text(&e);
        assert!(text.contains(path), "{text}");
    }

    #[test]
    fn not_found_names_the_version_and_what_to_install() {
        let msg = not_found_message(&["libcupti.so.13: not found".into(), "/x: nope".into()]);
        assert_eq!(
            msg.lines().next(),
            Some(
                "could not load libcupti. Diescope needs CUPTI 13.3 or newer: install the CUDA \
                 toolkit or the nvidia-cuda-cupti package from PyPI, or set DIESCOPE_CUPTI \
                 (`diescope setup` says how)"
            )
        );
        assert!(
            msg.ends_with("\n  libcupti.so.13: not found\n  /x: nope"),
            "{msg}"
        );
    }

    #[test]
    fn a_too_old_cupti_says_which_and_what_to_do() {
        let old = check_cupti_version(26, "/usr/local/cuda/lib64/libcupti.so").unwrap_err();
        let msg = too_old_message(&old, &["libcupti.so.13: not found".into()]);
        assert_eq!(
            msg.lines().next(),
            Some(
                "libcupti version 12.8 loaded from /usr/local/cuda/lib64/libcupti.so; Diescope \
                 needs 13.3 or newer. Install CUDA 13.3 or newer, or the nvidia-cuda-cupti \
                 package from PyPI (`diescope setup` says how)"
            )
        );
        assert!(msg.ends_with("\n  libcupti.so.13: not found"), "{msg}");
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("diescope-load-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }

    /// The versioned name goes before the bare one, so a wheel's `libcupti.so.13` on
    /// `LD_LIBRARY_PATH` wins over ldconfig's `libcupti.so`; `DIESCOPE_CUPTI` goes first and
    /// the bare name last, after the libraries found in the search folders.
    #[test]
    fn candidates_try_the_versioned_name_first() {
        let c = cupti_candidates(None, &[]);
        assert_eq!(c, ["libcupti.so.13", "libcupti.so"]);
        let c = cupti_candidates(Some("/mine/libcupti.so"), &[]);
        assert_eq!(c, ["/mine/libcupti.so", "libcupti.so.13", "libcupti.so"]);

        let dir = scratch("candidates");
        let (with, without) = (dir.join("with"), dir.join("without"));
        touch(&with.join("libcupti.so.13"));
        std::fs::create_dir_all(&without).unwrap();
        let c = cupti_candidates(None, &[without, with.clone()]);
        assert_eq!(
            c,
            [
                "libcupti.so.13".to_string(),
                with.join("libcupti.so.13").to_string_lossy().into_owned(),
                "libcupti.so".to_string()
            ],
            "a folder without the library adds nothing"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `DIESCOPE_CUPTI` can name the library, the folder it's in, or the folder a wheel or
    /// NVIDIA's archive was unpacked to; a folder with none stands as written, so the error names it.
    #[test]
    fn diescope_cupti_can_name_a_folder() {
        let dir = scratch("env");
        let direct = dir.join("direct");
        let wheel = dir.join("wheel");
        let archive = dir.join("archive");
        let empty = dir.join("empty");
        touch(&direct.join("libcupti.so.13"));
        touch(&wheel.join("nvidia/cu13/lib/libcupti.so.13"));
        touch(&archive.join("lib/libcupti.so.13"));
        std::fs::create_dir_all(&empty).unwrap();
        let shown = |p: &Path| p.to_string_lossy().into_owned();
        assert_eq!(
            from_env_value(&shown(&direct)),
            shown(&direct.join("libcupti.so.13"))
        );
        assert_eq!(
            from_env_value(&shown(&wheel)),
            shown(&wheel.join("nvidia/cu13/lib/libcupti.so.13"))
        );
        assert_eq!(
            from_env_value(&shown(&archive)),
            shown(&archive.join("lib/libcupti.so.13"))
        );
        assert_eq!(from_env_value(&shown(&empty)), shown(&empty));
        let file = shown(&direct.join("libcupti.so.13"));
        assert_eq!(from_env_value(&file), file);
        assert_eq!(from_env_value("/nonexistent/lib.so"), "/nonexistent/lib.so");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Toolkits are tried newest first, then the wheel in diescope's own folder, the active
    /// virtual environment, and the user's Python packages.
    #[test]
    fn the_search_folders_are_toolkits_then_wheels() {
        let dir = scratch("search");
        let usr_local = dir.join("usr-local");
        for v in ["cuda-12.8", "cuda-13.3", "cuda-13.4", "cuda", "cuda-13.x"] {
            std::fs::create_dir_all(usr_local.join(v)).unwrap();
        }
        std::fs::create_dir_all(dir.join("venv/lib/python3.12/site-packages")).unwrap();
        std::fs::create_dir_all(dir.join("home/.local/lib/python3.10/site-packages")).unwrap();
        std::fs::create_dir_all(dir.join("home/.local/lib/python3.12/site-packages")).unwrap();
        let env = |name: &str| match name {
            "HOME" => Some(dir.join("home").to_string_lossy().into_owned()),
            "VIRTUAL_ENV" => Some(dir.join("venv").to_string_lossy().into_owned()),
            _ => None,
        };
        let dirs = search_dirs(env, &usr_local, &dir.join("opt-cuda"), "");
        let shown: Vec<String> = dirs
            .iter()
            .map(|d| d.strip_prefix(&dir).unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            shown,
            [
                "usr-local/cuda-13.4/targets/x86_64-linux/lib",
                "usr-local/cuda-13.4/extras/CUPTI/lib64",
                "usr-local/cuda-13.3/targets/x86_64-linux/lib",
                "usr-local/cuda-13.3/extras/CUPTI/lib64",
                "usr-local/cuda/targets/x86_64-linux/lib",
                "usr-local/cuda/extras/CUPTI/lib64",
                "opt-cuda/targets/x86_64-linux/lib",
                "opt-cuda/extras/CUPTI/lib64",
                "home/.local/share/diescope/cupti/lib",
                "home/.local/share/diescope/cupti/nvidia/cu13/lib",
                "venv/lib/python3.12/site-packages/nvidia/cu13/lib",
                "home/.local/lib/python3.10/site-packages/nvidia/cu13/lib",
                "home/.local/lib/python3.12/site-packages/nvidia/cu13/lib",
            ]
        );
        // XDG_DATA_HOME moves diescope's own folder, and no HOME leaves the user's out.
        let env = |name: &str| (name == "XDG_DATA_HOME").then(|| "/data".to_string());
        let dirs = search_dirs(env, &dir.join("none"), &dir.join("none"), "");
        assert!(dirs.contains(&PathBuf::from("/data/diescope/cupti/nvidia/cu13/lib")));
        assert!(dirs.contains(&PathBuf::from("/data/diescope/cupti/lib")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Under sudo, HOME is root's, and the folders of the user who ran it count too.
    #[test]
    fn sudo_searches_the_users_folders_too() {
        let passwd = "root:x:0:0:root:/root:/bin/bash\nana:x:1000:1000:A:/home/ana:/bin/bash\n";
        assert_eq!(home_in(passwd, "ana"), Some(PathBuf::from("/home/ana")));
        assert_eq!(home_in(passwd, "nobody"), None);
        assert_eq!(home_in("broken line", "broken line"), None);
        let env = |name: &str| match name {
            "HOME" => Some("/root".to_string()),
            "SUDO_USER" => Some("ana".to_string()),
            _ => None,
        };
        let dirs = search_dirs(env, Path::new("/none"), Path::new("/none"), passwd);
        let own = |home: &str| PathBuf::from(format!("{home}/.local/share/diescope/cupti/lib"));
        assert!(
            dirs.contains(&own("/root")) && dirs.contains(&own("/home/ana")),
            "{dirs:?}"
        );
    }

    /// Companions beside the chosen library are loaded by full path and kept, so the
    /// loader reuses them when libcupti asks for them by name. Only those that exist load.
    #[cfg(target_os = "linux")]
    #[test]
    fn companions_beside_the_library_are_preloaded() {
        // A real shared library, found by its full path.
        let lib = [
            "/lib/x86_64-linux-gnu",
            "/usr/lib/x86_64-linux-gnu",
            "/lib/aarch64-linux-gnu",
            "/usr/lib/aarch64-linux-gnu",
            "/usr/lib64",
            "/lib64",
        ]
        .into_iter()
        .map(Path::new)
        .find(|d| d.join("libm.so.6").is_file())
        .expect("libm.so.6");
        assert_eq!(preload(lib, &["libm.so.6", "libnot-here.so"]), 1);
        assert_eq!(preload(lib, &["libnot-here.so"]), 0);
        assert_eq!(preload(Path::new("/nonexistent"), SIBLINGS), 0);
        assert!(SIBLINGS.contains(&"libnvperf_host.so"));
    }
}
