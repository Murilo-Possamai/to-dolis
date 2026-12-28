//! Abrir junto com o sistema. O estado fica só no sistema, que também permite ligar e desligar por fora.

use std::path::PathBuf;

/// Argumento de quem abre no login: começa só na bandeja.
pub const TRAY_ARG: &str = "--tray";

/// No AppImage, o executável em uso é temporário; o que vale é o arquivo do usuário.
fn program() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE").map(PathBuf::from).or_else(|| std::env::current_exe().ok())
}

pub fn enabled() -> bool {
    system::enabled()
}

pub fn set(on: bool) -> Result<(), String> {
    let program = program().ok_or("executável não encontrado")?;
    system::set(on, &program.display().to_string())
}

/// Se o executável mudou de pasta, atualiza a entrada. Devolve se está ligado.
pub fn refresh() -> bool {
    let on = enabled();
    if on && !cfg!(debug_assertions) {
        let _ = set(true);
    }
    on
}

#[cfg(windows)]
mod system {
    use std::os::windows::process::CommandExt;

    const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    /// Onde o Gerenciador de Tarefas anota os programas desativados.
    const APPROVED: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    const NAME: &str = "to-dolis";

    pub fn reg(args: &[&str]) -> Option<String> {
        let out = std::process::Command::new("reg").args(args).creation_flags(0x0800_0000).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    pub fn add(key: &str, program: &str) -> bool {
        let command = format!("\"{program}\" {}", super::TRAY_ARG);
        reg(&["add", key, "/v", NAME, "/t", "REG_SZ", "/d", &command, "/f"]).is_some()
    }

    /// O primeiro byte ímpar quer dizer desativado.
    pub fn is_disabled(approved: &str) -> bool {
        let byte = approved.split("REG_BINARY").nth(1).and_then(|v| v.trim().get(..2)).and_then(|b| u8::from_str_radix(b, 16).ok());
        byte.is_some_and(|b| b % 2 == 1)
    }

    pub fn enabled() -> bool {
        reg(&["query", RUN, "/v", NAME]).is_some() && !reg(&["query", APPROVED, "/v", NAME]).is_some_and(|a| is_disabled(&a))
    }

    pub fn set(on: bool, program: &str) -> Result<(), String> {
        let ok = if on {
            reg(&["delete", APPROVED, "/v", NAME, "/f"]);
            add(RUN, program)
        } else {
            reg(&["delete", RUN, "/v", NAME, "/f"]).is_some() || !enabled()
        };
        ok.then_some(()).ok_or("reg".into())
    }
}

#[cfg(not(windows))]
mod system {
    use std::{env, fs, path::PathBuf};

    fn file() -> Option<PathBuf> {
        let config = env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
        Some(config.or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".config")))?.join("autostart/to-dolis.desktop"))
    }

    pub fn entry(program: &str) -> String {
        // Aspas e barras passam por dois níveis de escape no formato .desktop.
        let mut path = String::new();
        for c in program.chars() {
            match c {
                '\\' => path += r"\\\\",
                '"' | '`' | '$' => path.extend(['\\', '\\', c]),
                '%' => path += "%%",
                c => path.push(c),
            }
        }
        format!("[Desktop Entry]\nType=Application\nName=to-dolis\nExec=\"{path}\" {}\nTerminal=false\n", super::TRAY_ARG)
    }

    /// Os ambientes gráficos desativam por estas chaves, sem apagar o arquivo.
    pub fn is_on(entry: &str) -> bool {
        !entry.lines().map(|l| l.replace(' ', "")).any(|l| l == "Hidden=true" || l == "X-GNOME-Autostart-enabled=false")
    }

    pub fn enabled() -> bool {
        file().and_then(|f| fs::read_to_string(f).ok()).is_some_and(|e| is_on(&e))
    }

    pub fn set(on: bool, program: &str) -> Result<(), String> {
        let file = file().ok_or("HOME")?;
        if on {
            fs::create_dir_all(file.parent().unwrap()).and_then(|_| fs::write(&file, entry(program))).map_err(|e| e.to_string())
        } else if file.exists() {
            fs::remove_file(&file).map_err(|e| e.to_string())
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::system::*;

    #[cfg(windows)]
    #[test]
    fn registry_value_keeps_quotes() {
        // Chave de teste: não mexe na inicialização de verdade.
        let key = format!(r"HKCU\Software\to-dolis-test-{}", std::process::id());
        assert!(add(&key, r"C:\Meus Apps\to-dolis.exe"));
        let out = reg(&["query", &key, "/v", "to-dolis"]);
        reg(&["delete", &key, "/f"]);
        assert!(out.unwrap().contains(r#""C:\Meus Apps\to-dolis.exe" --tray"#));
        assert!(is_disabled("  to-dolis    REG_BINARY    030000004F2A"));
        assert!(!is_disabled("  to-dolis    REG_BINARY    020000000000") && !is_disabled(""));
    }

    #[cfg(not(windows))]
    #[test]
    fn desktop_entry() {
        assert!(entry("/home/ana/Meus Apps/to-dolis").contains("\nExec=\"/home/ana/Meus Apps/to-dolis\" --tray\n"));
        assert!(entry("/a$b%c").contains(r#"Exec="/a\\$b%%c""#));
        assert!(is_on(&entry("/x")));
        assert!(!is_on("[Desktop Entry]\nX-GNOME-Autostart-enabled=false\n"));
    }
}
