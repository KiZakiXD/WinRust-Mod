//! debloat apps: curated bloatware removal, chosen by hand, never blind.
//!
//! Only apps from the fixed list below are ever offered, and only when they are
//! actually installed. Nothing is removed without the user ticking it and then
//! confirming the exact names. Removal uses the official route: Remove-AppxPackage
//! for Store apps, the registry uninstall string for classic programs, winget as a
//! fallback. Every attempt is journaled so the user can see what went and reinstall
//! it later from the Microsoft Store or the vendor.
//!
//! Deliberately NOT on the list: Lenovo Vantage (battery charge limit), Microsoft
//! Edge and WebView2, Intel/Realtek drivers, Lenovo System Interface, Visual C++
//! and .NET runtimes. A test below keeps them out.

use super::*;
use std::io::BufRead;

/// One curated entry. `reg` matches a registry DisplayName (case-insensitive
/// substring), `appx` matches a Store package name (case-insensitive prefix).
struct Bloat {
    name: &'static str,
    reg: &'static [&'static str],
    appx: &'static [&'static str],
    winget: Option<&'static str>,
    safest: bool, // ticked by default: promoted junk nobody asked for
    note: fn() -> &'static str,
}

fn no_note() -> &'static str { "" }

fn catalog() -> Vec<Bloat> {
    vec![
        Bloat { name: "360 Total Security", reg: &["360 Total Security"], appx: &[], winget: None, safest: false,
            note: || t!("Windows Defender включится сам после удаления и перезагрузки.", "Windows Defender turns itself back on after removal and a restart.") },
        Bloat { name: "McAfee (trial)", reg: &["McAfee"], appx: &[], winget: None, safest: false,
            note: || t!("Windows Defender включится сам после удаления и перезагрузки.", "Windows Defender turns itself back on after removal and a restart.") },
        Bloat { name: "Norton (trial)", reg: &["Norton"], appx: &[], winget: None, safest: false,
            note: || t!("Windows Defender включится сам после удаления и перезагрузки.", "Windows Defender turns itself back on after removal and a restart.") },
        Bloat { name: "Microsoft OneDrive", reg: &["Microsoft OneDrive"], appx: &[], winget: Some("Microsoft.OneDrive"), safest: false,
            note: || t!("Сначала отвяжите ПК: значок облака в трее > Параметры > Учётная запись > Отключить этот компьютер. Локальные файлы останутся.", "Unlink this PC first: cloud icon in the tray > Settings > Account > Unlink this PC. Local files stay.") },
        Bloat { name: "Candy Crush", reg: &[], appx: &["king.com.CandyCrush"], winget: None, safest: true, note: no_note },
        Bloat { name: "Microsoft Solitaire Collection", reg: &[], appx: &["Microsoft.MicrosoftSolitaireCollection"], winget: None, safest: true, note: no_note },
        Bloat { name: "Clipchamp", reg: &[], appx: &["Clipchamp.Clipchamp"], winget: None, safest: true, note: no_note },
        Bloat { name: "TikTok", reg: &[], appx: &["BytedancePte.Ltd.TikTok"], winget: None, safest: true, note: no_note },
        Bloat { name: "Spotify (preinstalled)", reg: &[], appx: &["SpotifyAB.SpotifyMusic"], winget: None, safest: true, note: no_note },
        Bloat { name: "Microsoft Teams (personal)", reg: &["Microsoft Teams (personal)"], appx: &["MicrosoftTeams"], winget: None, safest: false, note: no_note },
        Bloat { name: "Microsoft Copilot app", reg: &[], appx: &["Microsoft.Copilot"], winget: None, safest: false, note: no_note },
        Bloat { name: "Microsoft OneNote", reg: &[], appx: &["Microsoft.Office.OneNote"], winget: None, safest: false, note: no_note },
        Bloat { name: "Xbox app", reg: &[], appx: &["Microsoft.GamingApp", "Microsoft.XboxApp"], winget: None, safest: false,
            note: || t!("Только приложение Xbox; Game Bar и игровые службы не трогаются.", "The Xbox app only; Game Bar and gaming services are not touched.") },
        Bloat { name: "Lenovo Now", reg: &["Lenovo Now"], appx: &[], winget: None, safest: true, note: no_note },
        Bloat { name: "Lenovo Welcome", reg: &["Lenovo Welcome"], appx: &[], winget: None, safest: true, note: no_note },
        Bloat { name: "WildTangent games", reg: &["WildTangent"], appx: &[], winget: None, safest: true, note: no_note },
    ]
}

/// Names that must never be offered, whatever the catalog grows into.
const PROTECTED: &[&str] = &[
    "Lenovo Vantage", "Microsoft Edge", "WebView2", "Intel", "Realtek",
    "Lenovo System Interface", "Visual C++", ".NET",
];

fn protected(display: &str) -> bool {
    let d = display.to_lowercase();
    PROTECTED.iter().any(|p| d.contains(&p.to_lowercase()))
}

struct Found {
    idx: usize,                 // into catalog()
    display: String,            // the name as installed
    uninstall: Option<String>,  // registry uninstall string, classic programs
    appx: Option<String>,       // full Store package name
}

const UNINSTALL_KEYS: &[&str] = &[
    r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
    r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
    r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
];

fn registry_apps() -> Vec<(String, Option<String>)> {
    let mut out = vec![];
    for root in UNINSTALL_KEYS {
        for sub in reg::subkeys(root) {
            let key = format!(r"{root}\{sub}");
            let Some(name) = reg::get_text(&key, "DisplayName") else { continue };
            if reg::get_dword(&key, "SystemComponent") == Some(1) {
                continue;
            }
            let un = reg::get_text(&key, "QuietUninstallString")
                .or_else(|| reg::get_text(&key, "UninstallString"));
            out.push((name, un));
        }
    }
    out
}

fn appx_packages() -> Vec<String> {
    let (ok, out) = ps("Get-AppxPackage | ForEach-Object { $_.PackageFullName }");
    if !ok {
        return vec![];
    }
    out.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}

fn detect() -> Vec<Found> {
    let cat = catalog();
    let regs = registry_apps();
    let pkgs = appx_packages();
    let mut found = vec![];
    for (idx, b) in cat.iter().enumerate() {
        let mut hit: Option<Found> = None;
        for p in &pkgs {
            if b.appx.iter().any(|a| p.to_lowercase().starts_with(&a.to_lowercase())) && !protected(p) {
                hit = Some(Found { idx, display: b.name.into(), uninstall: None, appx: Some(p.clone()) });
                break;
            }
        }
        if hit.is_none() {
            for (name, un) in &regs {
                if b.reg.iter().any(|r| name.to_lowercase().contains(&r.to_lowercase())) && !protected(name) {
                    hit = Some(Found { idx, display: name.clone(), uninstall: un.clone(), appx: None });
                    break;
                }
            }
        }
        if let Some(f) = hit {
            found.push(f);
        }
    }
    found
}

fn journal_path() -> PathBuf {
    undo_path(Group::Base).with_file_name("removed-apps.txt")
}

fn journal(line: &str) {
    let path = journal_path();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "{secs} | {line}");
    }
}

/// Remove one app by its official route. Returns (ok, how it went).
fn remove_one(f: &Found) -> (bool, String) {
    let cat = catalog();
    let b = &cat[f.idx];
    if let Some(pkg) = &f.appx {
        let (ok, out) = ps(&format!("Remove-AppxPackage -Package {}", psq(pkg)));
        return (ok, if ok { "Remove-AppxPackage".into() } else { out.trim().to_string() });
    }
    if let Some(un) = &f.uninstall {
        // The vendor's own uninstaller, exactly as Windows Settings would run it.
        let (ok, out) = run("cmd.exe", &["/C", un]);
        if ok {
            return (true, "uninstall string".into());
        }
        if b.winget.is_none() {
            return (false, out.trim().to_string());
        }
    }
    if let Some(id) = b.winget {
        if has_winget() {
            let (ok, out) = run("winget", &["uninstall", "--id", id, "-e", "--silent",
                "--accept-source-agreements"]);
            return (ok, if ok { format!("winget {id}") } else { out.trim().to_string() });
        }
    }
    (false, t!("нет официального способа удаления", "no official uninstall route found").into())
}

fn print_list(found: &[Found], ticked: &[bool]) {
    let cat = catalog();
    for (i, f) in found.iter().enumerate() {
        let mark = if ticked[i] { "x" } else { " " };
        println!("  {}. [{mark}] {}", i + 1, f.display);
        let note = (cat[f.idx].note)();
        if !note.is_empty() {
            println!("       {note}");
        }
    }
}

/// `debloat apps` lists what was found; `debloat apps --apply` lets the user
/// tick, confirm the exact names, and only then removes.
pub(super) fn apps(apply: bool) -> Result<(), String> {
    let found = detect();
    if found.is_empty() {
        println!("{}", t!("Из списка лишнего ничего не установлено. Чисто.", "Nothing from the bloatware list is installed. Clean already."));
        return Ok(());
    }
    let cat = catalog();
    let mut ticked: Vec<bool> = found.iter().map(|f| cat[f.idx].safest).collect();
    println!("{}", t!("Найдено лишнее (ничего не удалено):", "Bloatware found (nothing removed yet):"));
    print_list(&found, &ticked);
    if !apply {
        println!("{}", tf!("Удаление: debloat apps --apply. Журнал удалённого: {}",
            "To remove: debloat apps --apply. Removal journal: {}", journal_path().display()));
        return Ok(());
    }
    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    loop {
        println!("{}", t!("Номера через пробел — переключить отметку, пустая строка — дальше:",
            "Type numbers separated by spaces to toggle, empty line to continue:"));
        let Some(Ok(line)) = lines.next() else { return Ok(()) };
        let line = line.trim();
        if line.is_empty() {
            break;
        }
        for tok in line.split_whitespace() {
            if let Ok(n) = tok.parse::<usize>() {
                if n >= 1 && n <= ticked.len() {
                    ticked[n - 1] = !ticked[n - 1];
                }
            }
        }
        print_list(&found, &ticked);
    }
    let chosen: Vec<&Found> = found.iter().zip(&ticked).filter(|(_, t)| **t).map(|(f, _)| f).collect();
    if chosen.is_empty() {
        println!("{}", t!("Ничего не отмечено, ничего не удалено.", "Nothing ticked, nothing removed."));
        return Ok(());
    }
    println!("{}", t!("Будут удалены именно эти приложения:", "Exactly these apps will be removed:"));
    for f in &chosen {
        println!("  - {}", f.display);
    }
    println!("{}", t!("Их можно поставить обратно из Microsoft Store или с сайта производителя.",
        "They can be reinstalled later from the Microsoft Store or the vendor's site."));
    print!("{}", t!("Напишите REMOVE для подтверждения: ", "Type REMOVE to confirm: "));
    let _ = io::stdout().flush();
    let Some(Ok(answer)) = lines.next() else { return Ok(()) };
    if answer.trim() != "REMOVE" {
        println!("{}", t!("Отменено, ничего не удалено.", "Cancelled, nothing removed."));
        return Ok(());
    }
    let mut failed = 0;
    for f in &chosen {
        let (ok, how) = remove_one(f);
        let verdict = if ok { t!("удалено", "removed") } else { t!("НЕ удалено", "NOT removed") };
        println!("{}: {} ({})", f.display, verdict, how);
        journal(&format!("{} | {} | {}", f.display, if ok { "removed" } else { "failed" }, how));
        if !ok {
            failed += 1;
        }
    }
    println!("{}", tf!("Готово. Журнал: {}", "Done. Journal: {}", journal_path().display()));
    if failed > 0 {
        return Err(tf!("{failed} приложение(я) не удалилось; подробности выше и в журнале",
            "{failed} app(s) could not be removed; details above and in the journal"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_apps_are_never_in_the_catalog() {
        for b in catalog() {
            assert!(!protected(b.name), "{} is protected", b.name);
            for r in b.reg {
                assert!(!protected(r), "pattern {r} could match a protected app");
            }
            for a in b.appx {
                assert!(!protected(a), "package {a} could match a protected app");
            }
        }
        // The names Cahya relies on stay untouchable even if detection saw them.
        for name in ["Lenovo Vantage", "Microsoft Edge", "Microsoft Edge WebView2 Runtime",
            "Intel(R) Graphics Driver", "Realtek Audio", "Lenovo System Interface Foundation",
            "Microsoft Visual C++ 2015-2022 Redistributable", "Microsoft .NET Runtime"] {
            assert!(protected(name), "{name} must be protected");
        }
    }

    #[test]
    fn only_promoted_junk_is_ticked_by_default() {
        for b in catalog() {
            if b.safest {
                assert!(b.reg.is_empty() || b.name.starts_with("Lenovo") || b.name.starts_with("WildTangent"),
                    "{} is pre-ticked but is a real program", b.name);
            }
        }
        // Antivirus and OneDrive always need an explicit tick.
        for name in ["360 Total Security", "Microsoft OneDrive"] {
            assert!(!catalog().iter().find(|b| b.name == name).unwrap().safest);
        }
    }
}
