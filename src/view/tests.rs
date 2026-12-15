use super::*;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("diescope-view-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The report folder `name` in `root`, written from the llama recording.
fn llama(root: &Path, name: &str) -> PathBuf {
    let dir = root.join(name);
    crate::run::write_llama(&dir);
    dir
}

/// `dir`'s report.json with `change` made to it.
fn rewrite(dir: &Path, change: impl FnOnce(&mut Value)) {
    let path = dir.join("report.json");
    let mut record: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    change(&mut record);
    std::fs::write(&path, record.to_string()).unwrap();
}

/// The page `diescope view FOLDERS --out ROOT/page.html` writes, or its error.
fn view(root: &Path, folders: &[&Path]) -> Result<String> {
    let out = root.join("page.html");
    let _ = std::fs::remove_file(&out);
    let folders: Vec<PathBuf> = folders.iter().map(|f| f.to_path_buf()).collect();
    write_page(&folders, &out)?;
    Ok(std::fs::read_to_string(out).unwrap())
}

/// Each run's label on `page`, in order.
fn labels(page: &str) -> Vec<&str> {
    (page.split("<h2>").skip(1))
        .map(|s| &s[..s.find("</h2>").unwrap()])
        .collect()
}

/// The value in the headline row `name`.
fn row<'p>(page: &'p str, name: &str) -> &'p str {
    let start = format!("<th>{name}</th><td>");
    let at = page.find(&start).unwrap_or_else(|| panic!("no {name} row")) + start.len();
    &page[at..at + page[at..].find("</td>").unwrap()]
}

/// The note in the headline row `name`.
fn note<'p>(page: &'p str, name: &str) -> &'p str {
    let value = row(page, name);
    let at = page
        .find(&format!("<th>{name}</th><td>{value}</td><td>"))
        .unwrap();
    let at = at + format!("<th>{name}</th><td>{value}</td><td>").len();
    &page[at..at + page[at..].find("</td>").unwrap()]
}

/// The inside of each tag in `page`, `<` and `>` left off.
fn tags(page: &str) -> impl Iterator<Item = &str> {
    (page.split('<').skip(1)).map(|t| &t[..t.find('>').unwrap()])
}

/// The names of the elements in `page`, in order.
fn elements(page: &str) -> Vec<&str> {
    tags(page)
        .map(|t| t.split_whitespace().next().unwrap())
        .collect()
}

/// The points the chart's line in `color` passes through, each unbroken stretch on its own.
fn drawn(page: &str, color: &str) -> Vec<Vec<(f64, f64)>> {
    let attr = |tag: &str, name: &str| {
        let at = tag.find(&format!("{name}=\"")).unwrap() + name.len() + 2;
        tag[at..at + tag[at..].find('"').unwrap()].to_string()
    };
    let point = |p: &str| {
        let (x, y) = p.trim_start_matches('L').split_once(',').unwrap();
        (x.parse().unwrap(), y.parse().unwrap())
    };
    let path = tags(page).find(|t| t.starts_with("path") && attr(t, "stroke") == color);
    path.map(|tag| attr(tag, "d"))
        .unwrap_or_default()
        .split('M')
        .filter(|s| !s.trim().is_empty())
        .map(|stretch| stretch.split_whitespace().map(point).collect())
        .collect()
}

#[test]
fn a_report_folder_renders_as_a_page() {
    let root = scratch("renders");
    let page = view(&root, &[&llama(&root, "llama")]).unwrap();
    assert_eq!(row(&page, render::GPU_UTIL), "91.7%");
    assert_eq!(row(&page, render::DIE_UTIL), "52.1%");
    assert_eq!(row(&page, "Utilization gap"), "39.6 percentage points");
    assert_eq!(
        note(&page, render::DIE_UTIL),
        "limiting unit: Load/store (compute-limited)"
    );
    assert!(!drawn(&page, GPU_UTIL_COLOR).is_empty(), "{page}");
    assert!(!drawn(&page, DIE_UTIL_COLOR).is_empty(), "{page}");
    // Emptied, each file takes its line off the chart.
    for (file, color) in [
        ("samples.csv", DIE_UTIL_COLOR),
        ("gpu_util.csv", GPU_UTIL_COLOR),
    ] {
        let dir = llama(&root, file);
        let text = std::fs::read_to_string(dir.join(file)).unwrap();
        std::fs::write(dir.join(file), text.lines().next().unwrap()).unwrap();
        assert!(
            drawn(&view(&root, &[&dir]).unwrap(), color).is_empty(),
            "{file}"
        );
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// The page's headline is `run`'s: its first line, the busiest engine's name, and the run
/// without chip samples.
#[test]
fn the_headline_is_the_one_run_prints() {
    let root = scratch("headline");
    let dir = llama(&root, "llama");
    let page = view(&root, &[&dir]).unwrap();
    assert_eq!(note(&page, "Engines"), "Video encode");
    assert!(page.contains(" s on NVIDIA GeForce RTX 5070 Ti Laptop GPU (GB205)</p>"));
    rewrite(&dir, |r| r["results"]["chip_coverage"] = 0.5.into());
    let page = view(&root, &[&dir]).unwrap();
    assert!(page.contains("(GB205), partial (counters covered 50.0% of the run)</p>"));
    rewrite(&dir, |r| r["results"]["die_util_pct"] = Value::Null);
    let page = view(&root, &[&dir]).unwrap();
    assert_eq!(row(&page, render::DIE_UTIL), "n/a");
    assert_eq!(note(&page, render::DIE_UTIL), "no chip samples in the run");
    assert!(!page.contains("<th>Compute</th>"), "{page}");
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_page_shows_the_notes_run_printed() {
    let root = scratch("notes");
    let dir = llama(&root, "out");
    let text = "1 other process holds a compute context on this GPU during the run";
    rewrite(&dir, |r| r["notes"] = serde_json::json!([text]));
    let page = view(&root, &[&dir]).unwrap();
    assert!(page.contains(&format!("<p>Note: {text}.</p>")), "{page}");
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_page_says_how_a_command_that_didnt_exit_0_ended() {
    let root = scratch("status");
    let page = view(&root, &[&llama(&root, "out")]).unwrap();
    assert!(!page.contains("class=\"status\""), "exit 0 needs no status");
    for (field, value, status) in [
        ("exit_code", 3, "Exit code 3"),
        ("killed_by_signal", 9, "Killed by signal 9"),
        ("stopped_by_signal", 2, "Stopped by signal 2"),
    ] {
        let dir = llama(&root, "out");
        rewrite(&dir, |r| r[field] = value.into());
        let page = view(&root, &[&dir]).unwrap();
        assert!(
            page.contains(&format!("<h2>out</h2>\n<p class=\"status\">{status}</p>\n")),
            "{page}"
        );
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// A bin as wide as the run is the run, so its numbers are report.json's.
#[test]
fn a_bin_is_worked_out_as_the_run_is() {
    let root = scratch("bin");
    let dir = llama(&root, "llama");
    let (record, elapsed_ns) = record(&dir).unwrap();
    let samples = rows(&dir.join("samples.csv"), "die_util_pct", elapsed_ns).unwrap();
    let util = rows(&dir.join("gpu_util.csv"), "gpu_util_pct", elapsed_ns).unwrap();
    let [bin] = &bins(&samples, &util, elapsed_ns, elapsed_ns, false)[..] else {
        panic!("one bin");
    };
    let near = |a: f64, k: &str| (a - record["results"][k].as_f64().unwrap()).abs() < 1e-6;
    assert!(near(bin.die.unwrap(), "die_util_pct"), "{:?}", bin.die);
    assert!(near(bin.gpu.unwrap(), "gpu_util_pct"), "{:?}", bin.gpu);
    std::fs::remove_dir_all(&root).unwrap();
}

/// A sample across a bin's edge counts in each bin for its time there, and GPU-Util that
/// covers too little of a bin's chip-sampled time isn't drawn there.
#[test]
fn each_bin_counts_only_its_own_time() {
    const S: u64 = 1_000_000_000;
    let samples = [(0, 3 * S / 2, 20.0), (3 * S / 2, 2 * S, 80.0)];
    let util = [(0, 6 * S / 5, 50.0)];
    let b = bins(&samples, &util, 2 * S, S, false);
    assert_eq!(
        b.iter().map(|b| (b.die, b.gpu)).collect::<Vec<_>>(),
        [(Some(20.0), Some(50.0)), (Some(50.0), None)]
    );
}

/// Rows a person wrote by hand can overlap or sum past f64's range, and report.json can
/// give any length; no bin breaks on them.
#[test]
fn hostile_rows_give_no_bin_a_value_that_isnt_finite() {
    const S: u64 = 1_000_000_000;
    let root = scratch("hostile");
    let path = root.join("rows.csv");
    for text in ["0,10,50\n1,10,50\n2,3,50\n", "0,0.5,1e308\n0.5,1,-1e308\n"] {
        std::fs::write(&path, format!("t_start_s,t_end_s,v\n{text}")).unwrap();
        let rows = rows(&path, "v", 10 * S).unwrap();
        assert!(rows.windows(2).all(|w| w[0].1 <= w[1].0), "{rows:?}");
        for b in bins(&rows, &rows, 10 * S, S, false) {
            assert!(b.die.is_none_or(f64::is_finite) && b.gpu.is_none_or(f64::is_finite));
        }
    }
    let longest = u64::MAX - 1;
    assert_eq!(
        bins(&[], &[], longest, bin_ns(longest), false).len() as u64,
        MAX_BINS
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// A bin holds one mean, so the chart draws it flat across the bin's width rather than as a
/// slope to the next one; round time ticks and the lines' names say where and which.
#[test]
fn each_bin_is_drawn_flat_across_its_width() {
    const S: u64 = 1_000_000_000;
    let bins = [
        Bin {
            start_ns: 0,
            end_ns: S,
            gpu: Some(50.0),
            die: Some(20.0),
        },
        Bin {
            start_ns: S,
            end_ns: 2 * S,
            gpu: None,
            die: Some(50.0),
        },
    ];
    let page = chart(&bins, 2 * S, S);
    assert_eq!(
        drawn(&page, DIE_UTIL_COLOR),
        [[
            (40.0, 192.0),
            (345.0, 192.0),
            (345.0, 120.0),
            (650.0, 120.0)
        ]]
    );
    assert_eq!(
        drawn(&page, GPU_UTIL_COLOR),
        [[(40.0, 120.0), (345.0, 120.0)]]
    );
    for text in [">0 s<", ">0.5 s<", ">2 s<", ">GPU-Util<", ">DIE-Util<"] {
        assert!(page.contains(text), "{text} in {page}");
    }
}

/// GPU-Util is weighted over the chip samples, so where they stop both lines break.
#[test]
fn a_hole_in_the_samples_breaks_both_lines() {
    let root = scratch("hole");
    let dir = llama(&root, "llama");
    drop_samples_from_3_to_5_s(&dir);
    let page = view(&root, &[&dir]).unwrap();
    assert_eq!(drawn(&page, DIE_UTIL_COLOR).len(), 2, "{page}");
    assert_eq!(drawn(&page, GPU_UTIL_COLOR).len(), 2, "{page}");
    std::fs::remove_dir_all(&root).unwrap();
}

fn drop_samples_from_3_to_5_s(dir: &Path) {
    let text = std::fs::read_to_string(dir.join("samples.csv")).unwrap();
    let kept: Vec<&str> = (text.lines().enumerate())
        .filter(|(i, line)| {
            let start: f64 = line.split(',').next().unwrap().parse().unwrap_or(0.0);
            *i == 0 || !(3.0..5.0).contains(&start)
        })
        .map(|(_, line)| line)
        .collect();
    std::fs::write(dir.join("samples.csv"), kept.join("\n")).unwrap();
}

#[test]
fn the_page_is_one_self_contained_file() {
    let root = scratch("self-contained");
    let page = view(&root, &[&llama(&root, "out")]).unwrap();
    for loads in [" src=", " href=", "url(", "@import", "<link"] {
        assert!(!page.contains(loads), "{loads}");
    }
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_page_runs_no_script() {
    let root = scratch("no-script");
    let page = view(&root, &[&llama(&root, "out")]).unwrap();
    assert!(!page.to_lowercase().contains("<script"));
    for tag in tags(&page) {
        let attributes = tag.split_whitespace().skip(1);
        assert!(
            !attributes
                .clone()
                .any(|a| a.to_lowercase().starts_with("on")),
            "{tag}"
        );
    }
    let head = &page[page.find("<head>").unwrap() + "<head>".len()..];
    assert!(
        head.trim_start().starts_with(
            "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; \
             style-src 'unsafe-inline'; form-action 'none'; base-uri 'none'\">"
        ),
        "{head}"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn text_from_a_run_is_escaped() {
    let root = scratch("escaped");
    // Every run has a note, so a page differs from the plain one only by what's escaped.
    let noted = |name: &str| {
        let dir = llama(&root, name);
        rewrite(&dir, |r| r["notes"] = serde_json::json!(["a note"]));
        dir
    };
    let plain: Vec<String> = elements(&view(&root, &[&noted("plain")]).unwrap())
        .into_iter()
        .map(String::from)
        .collect();
    let rows = [
        ("gpu.name", "<img src=x onerror=alert(1)>"),
        ("gpu.name", "</style><h1>"),
        ("gpu.name", "' onfocus='x"),
        ("gpu.name", "NVIDIA \u{202E}evil"),
        ("command", "\" onmouseover=\"x"),
        ("command", "<a href=javascript:x>"),
        ("notes", "<script>alert(1)</script>"),
    ];
    for (i, (place, text)) in rows.into_iter().enumerate() {
        let dir = noted(&format!("plain{i}"));
        rewrite(&dir, |r| match place {
            "gpu.name" => r["gpu"]["name"] = text.into(),
            "notes" => r["notes"] = serde_json::json!([text]),
            _ => r["command"][1] = text.into(),
        });
        let page = view(&root, &[&dir]).unwrap();
        assert_eq!(elements(&page), plain, "{text}");
        assert!(!page.contains(text), "{text}");
        assert!(page.contains(&html(text)), "{text}");
        assert!(!page.contains('\u{202E}'), "{text}");
    }
    // The folder name is the run's label.
    let text = "<img src=x onerror=x>";
    let page = view(&root, &[&noted(text)]).unwrap();
    assert_eq!(elements(&page), plain);
    assert!(
        page.contains("<h2>&lt;img src=x onerror=x&gt;</h2>"),
        "{page}"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_file_view_doesnt_read_never_reaches_the_page() {
    let root = scratch("chart-svg");
    let dir = llama(&root, "out");
    std::fs::write(
        dir.join("chart.svg"),
        "<svg><script>alert(1)</script></svg>",
    )
    .unwrap();
    let page = view(&root, &[&dir]).unwrap();
    assert!(!page.contains("<script"));
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn view_refuses_a_report_folder_whose_files_it_cant_trust() {
    let root = scratch("refuses");
    let rows = [
        ("samples.csv", "a symlink", "isn't a regular file"),
        ("gpu_util.csv", "a FIFO", "isn't a regular file"),
        (
            "samples.csv",
            "1e999",
            "holds a value that isn't a finite number",
        ),
        ("gpu_util.csv", "no t_end_s", "lacks a t_end_s column"),
    ];
    for (i, (file, fault, reason)) in rows.into_iter().enumerate() {
        let dir = llama(&root, &format!("out{i}"));
        let path = dir.join(file);
        let text = std::fs::read_to_string(&path).unwrap();
        match fault {
            // To a good copy, so only the link itself is refused.
            "a symlink" => {
                let copy = dir.join("copy.csv");
                std::fs::rename(&path, &copy).unwrap();
                std::os::unix::fs::symlink(&copy, &path).unwrap();
            }
            "a FIFO" => {
                std::fs::remove_file(&path).unwrap();
                let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
                assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o644) }, 0);
            }
            "1e999" => std::fs::write(&path, text + "0.1,0.2,1e999\n").unwrap(),
            _ => std::fs::write(&path, text.replacen("t_end_s", "t_stop_s", 1)).unwrap(),
        }
        let e = view(&root, &[&dir]).unwrap_err().to_string();
        assert_eq!(
            e,
            format!(
                "{}/{file} {reason}. Pass a folder that `diescope run --report` wrote.",
                dir.display()
            )
        );
        assert!(!root.join("page.html").exists(), "{file}");
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// A folder's name can carry terminal escapes.
#[test]
fn names_printed_are_printable_ascii() {
    let root = scratch("ascii");
    let dir = root.join("evil\u{1b}[2J");
    std::fs::create_dir_all(&dir).unwrap();
    let e = view(&root, &[&dir]).unwrap_err().to_string();
    assert!(e.contains("evil?[2J holds no Diescope report."), "{e}");
    assert!(e.chars().all(|c| c == ' ' || c.is_ascii_graphic()), "{e}");
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_newer_report_schema_is_named() {
    let root = scratch("schema");
    let dir = llama(&root, "future");
    let path = dir.join("report.json");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replacen("\"schema\": 1", "\"schema\": 2", 1)).unwrap();
    let e = view(&root, &[&dir]).unwrap_err().to_string();
    assert!(
        e.ends_with(
            "future is report schema 2, and this diescope reads schema 1. Run `cargo install \
             diescope` to update."
        ),
        "{e}"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn view_finds_runs_inside_a_folder_and_labels_each_by_its_path() {
    let root = scratch("finds");
    // Made out of order, and compared byte by byte, so node10 comes before node2.
    for node in ["node2", "node1", "node10"] {
        llama(&root, &format!("fleet/{node}/run"));
    }
    let page = view(&root, &[&root.join("fleet")]).unwrap();
    assert_eq!(
        labels(&page),
        ["fleet/node1/run", "fleet/node10/run", "fleet/node2/run"]
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn view_follows_no_symlink() {
    let root = scratch("no-follow");
    llama(&root, "theirs/a");
    let private = llama(&root, "private-run");
    std::os::unix::fs::symlink(&private, root.join("theirs/x")).unwrap();
    let page = view(&root, &[&root.join("theirs")]).unwrap();
    assert_eq!(labels(&page), ["theirs/a"]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn view_refuses_an_input_it_cant_read() {
    let root = scratch("inputs");
    std::fs::create_dir(root.join("empty")).unwrap();
    std::fs::write(root.join("notes.json"), "{}").unwrap();
    let future = llama(&root, "future");
    rewrite(&future, |r| r["schema"] = 2.into());
    let broken = llama(&root, "broken/run");
    std::fs::write(broken.join("samples.csv"), "t_start_s,t_end_s\n").unwrap();
    let pass = "Pass a folder that `diescope run --report` wrote.";
    for (name, error) in [
        ("empty", format!("empty holds no Diescope report. {pass}")),
        (
            "broken",
            format!("broken holds no Diescope report view can read. {pass}"),
        ),
        ("gone", format!("gone doesn't exist. {pass}")),
        (
            "notes.json",
            format!("notes.json isn't a Diescope report. {pass}"),
        ),
        (
            "future",
            "future is report schema 2, and this diescope reads schema 1. Run `cargo install \
             diescope` to update."
                .into(),
        ),
    ] {
        let e = view(&root, &[&root.join(name)]).unwrap_err().to_string();
        assert_eq!(e, format!("{}/{error}", root.display()), "{name}");
        assert!(!root.join("page.html").exists(), "{name}");
    }
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn view_doesnt_look_inside_a_report_folder() {
    let root = scratch("nested");
    llama(&root, "out/inner");
    llama(&root, "out");
    let page = view(&root, &[&root.join("out")]).unwrap();
    assert_eq!(labels(&page), ["out"]);
    std::fs::remove_dir_all(&root).unwrap();
}

/// An empty or relative value would put the page in the folder `view` is run from.
#[test]
fn the_cache_folder_is_xdg_cache_home_else_home_cache() {
    let root = scratch("cache");
    let (xdg, home) = (root.join("xdg"), root.join("home"));
    let page = |xdg: &Path, home: &Path| {
        default_page(|k| match k {
            "XDG_CACHE_HOME" => Some(xdg.into()),
            "HOME" => Some(home.into()),
            _ => None,
        })
    };
    let nothing = Path::new("");
    assert_eq!(
        page(&xdg, &home).unwrap(),
        xdg.join("diescope/view/index.html")
    );
    for unset in [nothing, Path::new("cache")] {
        let home_only = page(unset, &home).unwrap();
        assert_eq!(home_only, home.join(".cache/diescope/view/index.html"));
        assert!(home_only.parent().unwrap().is_dir());
    }
    let e = page(nothing, nothing).unwrap_err().to_string();
    assert_eq!(e, "no cache folder for the page: set HOME, or pass --out");
    std::fs::remove_dir_all(&root).unwrap();
}

/// One folder the person can't read shouldn't hide the rest of a fleet.
#[test]
fn an_unreadable_folder_is_skipped_while_walking() {
    use std::os::unix::fs::PermissionsExt;
    let root = scratch("unreadable");
    llama(&root, "fleet/node1/run");
    llama(&root, "fleet/node2/run");
    let locked = root.join("fleet/node2");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads it anyway, so then there's nothing to test.
    if std::fs::read_dir(&locked).is_err() {
        let page = view(&root, &[&root.join("fleet")]).unwrap();
        assert_eq!(labels(&page), ["fleet/node1/run"]);
    }
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::remove_dir_all(&root).unwrap();
}

/// chart.csv is the chart's own bins, so whatever draws from it draws what view draws.
#[test]
fn chart_csv_holds_the_bins_view_draws() {
    let root = scratch("chart-csv");
    let dir = llama(&root, "llama");
    let (_, elapsed_ns) = record(&dir).unwrap();
    let (want, _) = folder_bins(&dir, elapsed_ns, false).unwrap();
    let text = std::fs::read_to_string(dir.join("chart.csv")).unwrap();
    let mut lines = text.lines();
    assert_eq!(
        lines.next(),
        Some("t_start_s,t_end_s,gpu_util_pct,die_util_pct")
    );
    let got: Vec<Vec<&str>> = lines.map(|l| l.split(',').collect()).collect();
    assert_eq!(got.len(), want.len());
    let cell = |v: Option<f64>| v.map_or(String::new(), |v| v.to_string());
    for (row, bin) in got.iter().zip(&want) {
        assert_eq!(row[0].parse::<f64>().unwrap(), bin.start_ns as f64 / 1e9);
        assert_eq!(row[1].parse::<f64>().unwrap(), bin.end_ns as f64 / 1e9);
        assert_eq!(
            (row[2].to_string(), row[3].to_string()),
            (cell(bin.gpu), cell(bin.die))
        );
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// A bin no sample reached has no value, written as an empty cell.
#[test]
fn a_bin_with_no_value_is_an_empty_cell() {
    let root = scratch("chart-csv-hole");
    let dir = llama(&root, "llama");
    drop_samples_from_3_to_5_s(&dir);
    let (_, elapsed_ns) = record(&dir).unwrap();
    let text = chart_csv(&dir, elapsed_ns, false).unwrap();
    assert!(text.lines().skip(1).any(|l| l.ends_with(",,")), "{text}");
    std::fs::remove_dir_all(&root).unwrap();
}

/// A bin of a run with no chip samples takes GPU-Util over the whole bin.
#[test]
fn a_counterless_bin_has_gpu_util_over_the_whole_bin() {
    const S: u64 = 1_000_000_000;
    let util = [(0, 2 * S, 40.0)];
    let b = bins(&[], &util, 2 * S, S, true);
    assert_eq!(
        b.iter().map(|b| (b.die, b.gpu)).collect::<Vec<_>>(),
        [(None, Some(40.0)); 2]
    );
    let b = bins(&[], &util, 2 * S, S, false);
    assert!(b.iter().all(|b| b.gpu.is_none()));
}

/// Only a record whose `chip_counters` is false is counterless, whatever its notes say.
#[test]
fn a_record_is_counterless_by_its_key() {
    let key = |v: bool| serde_json::json!({ "measurement": { "chip_counters": v } });
    assert!(counterless(&key(false)));
    assert!(!counterless(&key(true)));
    assert!(!counterless(&serde_json::json!({})));
    let noted = serde_json::json!({ "notes": [render::NO_COUNTERS] });
    assert!(!counterless(&noted));
}

/// A report's `measurement.chip_counters`: absent means counters were read, a non-boolean fails.
#[test]
fn chip_counters_absent_true_false_and_wrong_type() {
    let root = scratch("chip-counters");
    let dir = llama(&root, "llama");
    let set = |v: Option<Value>| {
        rewrite(&dir, |r| match v.clone() {
            Some(v) => r["measurement"]["chip_counters"] = v,
            None => {
                r["measurement"]
                    .as_object_mut()
                    .unwrap()
                    .remove("chip_counters");
            }
        });
        record(&dir).map(|(r, _)| counterless(&r))
    };
    assert!(!set(None).unwrap());
    assert!(!set(Some(true.into())).unwrap());
    assert!(set(Some(false.into())).unwrap());
    for bad in [Value::from("false"), Value::from(0), Value::Null] {
        let e = set(Some(bad)).unwrap_err().to_string();
        assert!(e.contains("measurement.chip_counters"), "{e}");
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// A Mac report, whose GPU-Util source is IOReport's, is headed "GPU-Util (IOReport)".
#[test]
fn a_mac_report_names_gpu_util_for_ioreport() {
    let root = scratch("mac-label");
    let dir = llama(&root, "llama");
    let mac = |c: &mut Value| c["measurement"]["gpu_util_source"] = "ioreport-gpuph".into();
    let page = view(&root, &[&dir]).unwrap();
    assert_eq!(row(&page, "GPU-Util (nvidia-smi)"), "91.7%");
    rewrite(&dir, mac);
    let page = view(&root, &[&dir]).unwrap();
    assert_eq!(row(&page, "GPU-Util (IOReport)"), "91.7%");
    assert!(!page.contains("nvidia-smi"), "{page}");
    std::fs::remove_dir_all(&root).unwrap();
}

/// A record that read no chip counters shows how much of the run GPU-Util covers.
#[test]
fn a_counterless_record_shows_the_coverage_beside_gpu_util() {
    let root = scratch("coverage");
    let dir = llama(&root, "llama");
    rewrite(&dir, |r| {
        r["measurement"]["chip_counters"] = false.into();
        r["results"]["die_util_pct"] = Value::Null;
        r["results"]["gpu_util_coverage"] = 0.01.into();
    });
    let page = view(&root, &[&dir]).unwrap();
    assert_eq!(
        note(&page, "GPU-Util (nvidia-smi)"),
        "readings cover 1.0% of the run"
    );
    std::fs::remove_dir_all(&root).unwrap();
}
