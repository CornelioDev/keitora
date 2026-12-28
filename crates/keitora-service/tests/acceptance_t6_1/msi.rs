// SPDX-License-Identifier: MIT OR Apache-2.0

//! The MSI under test: where the environment says it is, what its database
//! holds, its files, and running `msiexec`. T-6.1 wrote it; T-5.5's
//! uninstall guard uses it too.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::windows::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use crate::folders::system_tool;

/// The absolute path of the MSI to test. Without it, the MSI's tests print
/// why and pass.
const MSI_ENV: &str = "KEITORA_TEST_MSI";

/// Set to `1` to also install and uninstall it, on a disposable computer.
pub(crate) const INSTALL_ENV: &str = "KEITORA_TEST_MSI_INSTALL";

/// How long one `msiexec` may take.
const MSIEXEC_LIMIT: Duration = Duration::from_secs(600);

/// `ERROR_INSTALL_ALREADY_RUNNING`: Windows is busy with another MSI.
const INSTALL_ALREADY_RUNNING: i32 = 1618;

/// What both scripts start with.
const PRELUDE: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
function Call($object, $name, $kind, $arguments) { $object.GetType().InvokeMember($name, $kind, $null, $object, $arguments) }
function Line($cells) {
    $texts = @($cells) | ForEach-Object { ([string]$_).Replace('\', '\\').Replace("`t", '\t').Replace("`r", '\r').Replace("`n", '\n') }
    [Console]::Out.WriteLine($texts -join "`t")
}
$installer = New-Object -ComObject WindowsInstaller.Installer
$installer.UILevel = 2
"#;

/// Prints the MSI `KEITORA_T61_MSI`, read only, one tab-separated line per
/// item: `S` a summary property, and `R` a row of a table as `column=value`
/// cells (a stream as its size).
const READ_SCRIPT: &str = r#"
$database = Call $installer 'OpenDatabase' 'InvokeMethod' @($env:KEITORA_T61_MSI, 0)
$summary = Call $database 'SummaryInformation' 'GetProperty' @(0)
foreach ($id in 7, 15) { Line @('S', $id, (Call $summary 'Property' 'GetProperty' @($id))) }
function Rows($table) {
    $view = Call $database 'OpenView' 'InvokeMethod' @("SELECT * FROM ``$table``")
    $null = Call $view 'Execute' 'InvokeMethod' $null
    $names = Call $view 'ColumnInfo' 'GetProperty' @(0)
    $types = Call $view 'ColumnInfo' 'GetProperty' @(1)
    $count = Call $names 'FieldCount' 'GetProperty' $null
    $rows = [System.Collections.ArrayList]::new()
    while ($null -ne ($record = Call $view 'Fetch' 'InvokeMethod' $null)) {
        $row = [ordered]@{}
        for ($i = 1; $i -le $count; $i++) {
            $isStream = (Call $types 'StringData' 'GetProperty' @($i)) -match '^[vV]'
            $row[(Call $names 'StringData' 'GetProperty' @($i))] = if ($isStream) { Call $record 'DataSize' 'GetProperty' @($i) } else { Call $record 'StringData' 'GetProperty' @($i) }
        }
        $null = $rows.Add($row)
    }
    $null = Call $view 'Close' 'InvokeMethod' $null
    , $rows
}
foreach ($row in (Rows '_Tables')) {
    $table = $row['Name']
    foreach ($item in (Rows $table)) {
        Line (@('R', $table) + @($item.Keys | ForEach-Object { "$_=$($item[$_])" }))
    }
}
"#;

/// Evaluates `KEITORA_T61_SCENARIOS`: prints a line per scenario with
/// Windows Installer's result for each condition: 0 false, 1 true, 2 none, 3
/// invalid. Opening the package this way installs nothing and ignores what
/// this computer has installed.
const EVALUATE_SCRIPT: &str = r#"
$asked = $env:KEITORA_T61_SCENARIOS | ConvertFrom-Json
$session = Call $installer 'OpenPackage' 'InvokeMethod' @($env:KEITORA_T61_MSI, 1)
foreach ($scenario in $asked.scenarios) {
    foreach ($property in $scenario.properties) { $null = Call $session 'Property' 'SetProperty' @($property.name, $property.value) }
    Line @($asked.conditions | ForEach-Object { Call $session 'EvaluateCondition' 'InvokeMethod' @([string]$_) })
    foreach ($property in $scenario.properties) { $null = Call $session 'Property' 'SetProperty' @($property.name, '') }
}
"#;

// ---------------------------------------------------------------------------
// The environment
// ---------------------------------------------------------------------------

/// The MSI the environment names; `None`, after printing why, without one.
pub(crate) fn msi_under_test(test: &str) -> Option<PathBuf> {
    let Some(msi) = std::env::var_os(MSI_ENV).filter(|value| !value.is_empty()) else {
        assert!(
            !install_requested(),
            "{INSTALL_ENV}=1 needs {MSI_ENV}, the MSI to install"
        );
        eprintln!(
            "skipped {test}: {MSI_ENV} isn't set (build an MSI with `just msi`; CI's MSI job runs \
             this)"
        );
        return None;
    };
    let msi = PathBuf::from(msi);
    assert!(
        msi.is_absolute() && msi.is_file(),
        "{MSI_ENV} is the absolute path of an MSI, not {}",
        msi.display()
    );
    Some(msi)
}

/// Whether the environment asks to install the MSI on this computer.
pub(crate) fn install_requested() -> bool {
    std::env::var_os(INSTALL_ENV).is_some_and(|value| value == "1")
}

// ---------------------------------------------------------------------------
// The database
// ---------------------------------------------------------------------------

/// One row of a table, by column name.
#[derive(Debug, Clone)]
pub(crate) struct Row(BTreeMap<String, String>);

impl Row {
    /// The cell of `column`, empty for null.
    pub(crate) fn text(&self, column: &str) -> &str {
        self.0
            .get(column)
            .unwrap_or_else(|| panic!("a column {column} in {self:?}"))
    }

    /// The number in `column`, 0 for null.
    pub(crate) fn number(&self, column: &str) -> i32 {
        match self.text(column) {
            "" => 0,
            text => text
                .parse()
                .unwrap_or_else(|error| panic!("{column} is a number in {self:?}: {error}")),
        }
    }

    /// The long name in `column`, which holds `short|long` or one name.
    pub(crate) fn long_name(&self, column: &str) -> &str {
        let text = self.text(column);
        text.split_once('|').map_or(text, |(_, long)| long)
    }
}

/// The MSI's tables, summary and evaluated conditions.
#[derive(Debug, Default)]
pub(crate) struct Database {
    tables: BTreeMap<String, Vec<Row>>,
    summary: BTreeMap<String, String>,
    conditions: BTreeMap<(String, String), bool>,
}

/// Runs [`PRELUDE`] and `script` on `msi` with `scenarios`, and returns the
/// cells of each line it prints.
fn run_script(script: &str, msi: &Path, scenarios: &str) -> Vec<Vec<String>> {
    let output = Command::new(system_tool(r"WindowsPowerShell\v1.0\powershell.exe"))
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
        ])
        .arg(format!("{PRELUDE}{script}"))
        .env_remove("PSModulePath")
        .env("KEITORA_T61_MSI", msi)
        .env("KEITORA_T61_SCENARIOS", scenarios)
        .stdin(Stdio::null())
        .output()
        .expect("runs Windows PowerShell");
    assert!(
        output.status.success(),
        "couldn't read the MSI's database: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("UTF-8")
        .lines()
        .map(|line| line.split('\t').map(unescape).collect())
        .collect()
}

/// The properties a scenario sets, by name.
pub(crate) type Properties = Vec<(String, String)>;

/// [`Properties`] from literals.
pub(crate) fn properties(pairs: &[(&str, &str)]) -> Properties {
    pairs
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

/// What Windows Installer makes of each of `conditions` with the properties
/// of each of `scenarios`: whether it holds. An empty condition does.
pub(crate) fn evaluate(
    msi: &Path,
    scenarios: &[Properties],
    conditions: &[&str],
) -> Vec<Vec<bool>> {
    let scenarios: Vec<_> = scenarios
        .iter()
        .map(|properties| {
            let properties: Vec<_> = properties
                .iter()
                .map(|(name, value)| serde_json::json!({ "name": name, "value": value }))
                .collect();
            serde_json::json!({ "properties": properties })
        })
        .collect();
    let asked = serde_json::json!({ "scenarios": scenarios, "conditions": conditions });
    let answers = run_script(EVALUATE_SCRIPT, msi, &asked.to_string());
    assert_eq!(answers.len(), scenarios.len(), "a line per scenario");
    answers
        .iter()
        .map(|line| {
            assert_eq!(line.len(), conditions.len(), "a result per condition");
            line.iter()
                .zip(conditions)
                .map(|(result, condition)| match result.as_str() {
                    "0" => false,
                    "1" | "2" => true,
                    other => panic!("the condition {condition:?} evaluates to {other:?}"),
                })
                .collect()
        })
        .collect()
}

impl Database {
    fn read(msi: &Path) -> Self {
        let mut database = Self::default();
        for cells in run_script(READ_SCRIPT, msi, "") {
            match cells.as_slice() {
                [kind, id, value] if kind == "S" => {
                    database.summary.insert(id.clone(), value.clone());
                }
                [kind, table, cells @ ..] if kind == "R" => {
                    let row = cells
                        .iter()
                        .map(|cell| {
                            let (name, value) = cell.split_once('=').expect("name=value");
                            (name.to_owned(), value.to_owned())
                        })
                        .collect();
                    database
                        .tables
                        .entry(table.clone())
                        .or_default()
                        .push(Row(row));
                }
                other => panic!("unexpected line: {other:?}"),
            }
        }
        assert!(!database.tables.is_empty(), "the MSI has tables");
        database.evaluate_scenarios(msi);
        database
    }

    /// Evaluates every action's condition of `InstallExecuteSequence` and
    /// every launch condition in the usual scenarios, for [`Database::holds`].
    fn evaluate_scenarios(&mut self, msi: &Path) {
        let some = "{11111111-2222-3333-4444-555555555555}";
        let installed = ("Installed", "2026/12/28 10:00:00");
        // msidbUpgradeAttributesOnlyDetect.
        let detected = |newer: bool| -> Properties {
            self.rows("Upgrade")
                .iter()
                .filter(|row| (row.number("Attributes") & 2 != 0) == newer)
                .map(|row| (row.text("ActionProperty").to_owned(), some.to_owned()))
                .collect()
        };
        let (names, scenarios): (Vec<_>, Vec<_>) = [
            ("install", Vec::new()),
            ("upgrade", detected(false)),
            ("downgrade", detected(true)),
            ("uninstall", properties(&[installed, ("REMOVE", "ALL")])),
            (
                "replaced",
                properties(&[installed, ("REMOVE", "ALL"), ("UPGRADINGPRODUCTCODE", some)]),
            ),
            (
                "repair",
                properties(&[installed, ("REINSTALL", "ALL"), ("REINSTALLMODE", "omus")]),
            ),
        ]
        .into_iter()
        .unzip();
        let (what, conditions): (Vec<String>, Vec<&str>) = self
            .rows("InstallExecuteSequence")
            .iter()
            .map(|row| (row.text("Action").to_owned(), row.text("Condition")))
            .chain(self.rows("LaunchCondition").iter().map(|row| {
                let condition = row.text("Condition");
                (format!("launch: {condition}"), condition)
            }))
            .unzip();
        let mut evaluated = BTreeMap::new();
        for (scenario, results) in names.iter().zip(evaluate(msi, &scenarios, &conditions)) {
            for (what, result) in what.iter().zip(results) {
                evaluated.insert(((*scenario).to_owned(), what.clone()), result);
            }
        }
        self.conditions = evaluated;
    }

    /// The rows of `table`; none if the MSI has no such table.
    pub(crate) fn rows(&self, table: &str) -> &[Row] {
        self.tables.get(table).map_or(&[], Vec::as_slice)
    }

    /// The row of `table` whose `column` is `value`.
    pub(crate) fn row(&self, table: &str, column: &str, value: &str) -> &Row {
        self.rows(table)
            .iter()
            .find(|row| row.text(column) == value)
            .unwrap_or_else(|| panic!("no row of {table} has {column} = {value:?}"))
    }

    /// The value of the property `name`, empty if it isn't set.
    pub(crate) fn property(&self, name: &str) -> &str {
        self.rows("Property")
            .iter()
            .find(|row| row.text("Property") == name)
            .map_or("", |row| row.text("Value"))
    }

    /// A property of the summary information, by its number.
    pub(crate) fn summary(&self, id: &str) -> &str {
        self.summary.get(id).map_or("", String::as_str)
    }

    /// When `action` runs in `InstallExecuteSequence`.
    pub(crate) fn sequence(&self, action: &str) -> i32 {
        self.row("InstallExecuteSequence", "Action", action)
            .number("Sequence")
    }

    /// Whether the condition of `what` holds in `scenario`: an action of
    /// `InstallExecuteSequence`, or `launch: <condition>`.
    pub(crate) fn holds(&self, scenario: &str, what: &str) -> bool {
        let key = (scenario.to_owned(), what.to_owned());
        *self
            .conditions
            .get(&key)
            .unwrap_or_else(|| panic!("no condition of {what} in {scenario}"))
    }

    /// The row of `File` whose file is named `name`.
    pub(crate) fn file(&self, name: &str) -> &Row {
        self.rows("File")
            .iter()
            .find(|row| row.long_name("FileName").eq_ignore_ascii_case(name))
            .unwrap_or_else(|| panic!("the MSI installs no {name}"))
    }

    /// Whether the formatted text `text` is the path of the file `name`:
    /// `[#FileKey]` (or `[!FileKey]`), or `[Folder]name`.
    pub(crate) fn is_path_of(&self, text: &str, name: &str) -> bool {
        let key = self.file(name).text("File");
        let text = text.trim_matches('"');
        text == format!("[#{key}]")
            || text == format!("[!{key}]")
            || (text.starts_with('[')
                && text
                    .split_once(']')
                    .is_some_and(|(_, rest)| rest.eq_ignore_ascii_case(name)))
    }
}

/// Undoes the escapes of [`PRELUDE`]'s `Line`.
fn unescape(cell: &str) -> String {
    let mut text = String::new();
    let mut characters = cell.chars();
    while let Some(character) = characters.next() {
        text.push(match character {
            '\\' => match characters.next() {
                Some('t') => '\t',
                Some('r') => '\r',
                Some('n') => '\n',
                Some(other) => other,
                None => panic!("an unfinished escape in {cell:?}"),
            },
            other => other,
        });
    }
    text
}

// ---------------------------------------------------------------------------
// The package
// ---------------------------------------------------------------------------

/// The MSI under test, read once per run.
#[derive(Debug)]
pub(crate) struct Package {
    /// The MSI.
    pub(crate) msi: PathBuf,
    /// Its database.
    pub(crate) database: Database,
    /// The folder that holds its files, from an administrative extraction,
    /// which registers nothing on this computer.
    pub(crate) files: PathBuf,
}

/// The package; `None`, after printing why, when no MSI is given.
pub(crate) fn package(test: &str) -> Option<&'static Package> {
    static PACKAGE: OnceLock<Package> = OnceLock::new();
    let msi = msi_under_test(test)?;
    Some(PACKAGE.get_or_init(|| {
        let folder = work_folder();
        let extracted = folder.join("extracted");
        let _ = fs::remove_dir_all(&extracted);
        fs::create_dir_all(&extracted).expect("creates the extraction folder");
        // Alone in a folder, so that it can't need another file next to it.
        let copy = extracted.join("package.msi");
        fs::copy(&msi, &copy).expect("copies the MSI");
        let target = extracted.join("files");
        let mut arguments = OsString::from("TARGETDIR=\"");
        arguments.push(&target);
        arguments.push("\"");
        let code = msiexec("/a", &copy, &arguments, "extract");
        assert_eq!(code, 0, "extracts the MSI's files: {}", log_tail("extract"));
        let service = find(&target, &|path| named(path, "keitora-service.exe"));
        let [service] = service.as_slice() else {
            panic!("the MSI has one keitora-service.exe, not {service:?}");
        };
        Package {
            database: Database::read(&msi),
            files: service.parent().expect("a folder").to_path_buf(),
            msi,
        }
    }))
}

/// This suite's folder, for extracted files and `msiexec`'s logs.
pub(crate) fn work_folder() -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("acceptance_t6_1_msi");
    fs::create_dir_all(&folder).expect("creates the suite's folder");
    folder
}

/// Whether `path`'s file name is `name`, ignoring case.
pub(crate) fn named(path: &Path, name: &str) -> bool {
    path.file_name()
        .is_some_and(|found| found.eq_ignore_ascii_case(name))
}

/// Every file under `folder` that `wanted` accepts.
pub(crate) fn find(folder: &Path, wanted: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir(folder) else {
        return found;
    };
    for entry in entries {
        let path = entry.expect("a folder entry").path();
        if path.is_dir() {
            found.extend(find(&path, wanted));
        } else if wanted(&path) {
            found.push(path);
        }
    }
    found
}

/// Where `msiexec` writes the log named `name`.
fn log_path(name: &str) -> PathBuf {
    work_folder().join(format!("{name}.log"))
}

/// Runs `msiexec <verb> <msi> /qn <arguments>`, logging to `log`, and returns
/// its exit code. It waits while Windows is busy with another MSI.
pub(crate) fn msiexec(verb: &str, msi: &Path, arguments: &OsString, log: &str) -> i32 {
    let start = Instant::now();
    loop {
        let mut child = Command::new(system_tool("msiexec.exe"))
            .arg(verb)
            .arg(msi)
            .args(["/qn", "/norestart", "/l*v"])
            .arg(log_path(log))
            // msiexec wants the quotes inside `NAME="value"`, not around it.
            .raw_arg(arguments)
            .stdin(Stdio::null())
            .spawn()
            .expect("starts msiexec");
        let status = loop {
            if let Some(status) = child.try_wait().expect("waits for msiexec") {
                break status;
            }
            if start.elapsed() > MSIEXEC_LIMIT {
                let _ = child.kill();
                panic!("msiexec {verb} takes too long: {}", log_tail(log));
            }
            thread::sleep(Duration::from_millis(200));
        };
        let code = status.code().expect("an exit code");
        if code != INSTALL_ALREADY_RUNNING {
            return code;
        }
        thread::sleep(Duration::from_secs(5));
    }
}

/// The whole log `name`, which `msiexec` writes in UTF-16.
pub(crate) fn log_text(name: &str) -> String {
    let bytes = fs::read(log_path(name)).unwrap_or_default();
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
        .collect();
    String::from_utf16_lossy(&units)
}

/// The lines of the log `name` that say what failed, and its last ones.
pub(crate) fn log_tail(name: &str) -> String {
    let text = log_text(name);
    let lines: Vec<&str> = text.lines().collect();
    let last = lines.len().saturating_sub(40);
    let shown: Vec<&str> = lines
        .iter()
        .enumerate()
        .filter(|(index, line)| {
            *index >= last || line.contains("eturn value 3") || line.contains("Error ")
        })
        .map(|(_, line)| *line)
        .collect();
    format!("{}:\n{}", log_path(name).display(), shown.join("\n"))
}
