# Portage PowerShell → Rust

Portage des quatre scripts PowerShell (`ddc.ps1`, `probe.ps1`, `enable_elmb.ps1`,
`install.ps1`) en un crate Rust : bibliothèque `elmb_boot_fix`, binaire console
`elmb` (`probe`, `enable`, `install`, `uninstall`) et binaire logon
`elmb-runner.exe` (sous-système Windows, sans console).

## Mapping API

| PowerShell | Rust |
| --- | --- |
| `DdcE.GetMonitors()` | `Ddc::monitors()` / `windows_backend::WindowsDdc` |
| `DdcE::ReadEe` (VCP `0xEE`, `9999` si échec) | `Ddc::read_elmb` (`READ_FAILED = 9999`) |
| `DdcE::WriteEe` | `Ddc::write_elmb` |
| `probe.ps1` | `elmb probe` / `elmb_boot_fix::probe` (exit 0/1/2) |
| `enable_elmb.ps1` | `elmb enable`, `elmb-runner.exe` / `elmb_boot_fix::enable` |
| `install.ps1` | `elmb install` |
| `install.ps1 -Uninstall` | `elmb uninstall` |
| Log `%LOCALAPPDATA%\elmb_boot.log` (rotation > 512 Ko) | `append_log_line` / `log_to_file` |

## Mapping tests

Le dépôt d'origine n'avait aucun test. Tests de caractérisation ajoutés
(`src/lib.rs`, module `tests`, 14 tests) :

| Comportement | Test |
| --- | --- |
| Probe sans moniteur, exit 1 | `probe_no_monitors_exit_1` |
| Probe : moniteur supporté + moniteur muet, sortie exacte | `probe_reports_supported_and_unanswered` |
| Probe : aucun moniteur supporté, exit 2, install avorte | `probe_all_unsupported_exit_2_and_install_aborts` |
| Erreur d'énumération propagée | `probe_propagates_error` |
| Déjà à 1 : idempotent, aucun write | `enable_already_one_is_idempotent` |
| Écriture + readback 1 | `enable_writes_and_confirms_readback` |
| Lecture échouée (9999) : ignorée à partir de l'essai 4 | `enable_read_failed_ignored_from_attempt_4` |
| 15 essais puis abandon (3 s après chaque essai, y compris le 15e) | `enable_gives_up_after_15_attempts_and_keeps_retry_sleep` |
| `write=False readback=9999` loggés | `enable_reports_write_false_and_readback_9999` |
| Aucun moniteur physique : 15 essais | `enable_no_monitor_found_retries` |
| Erreur d'énumération loggée | `enable_logs_monitor_enumeration_error` |
| Append + rotation > 512 Ko (exactement 512 Ko non tourné) | `log_appends_and_rotates_above_512kb`, `log_exact_512kb_is_not_rotated` |
| Erreurs de log ignorées | `log_errors_are_ignored` |

## Différences délibérées

- **Plus de PowerShell ni de VBS** : `install` copie `elmb.exe` et
  `elmb-runner.exe` dans `%USERPROFILE%\Tools\elmb\` et crée un raccourci
  `elmb.lnk` dans le dossier Démarrage (COM `IShellLinkW`) vers
  `elmb-runner.exe` (sous-système Windows, aucune fenêtre console). L'ancien
  script déposait `elmb.vbs` qui lançait PowerShell caché.
- Le raccourci s'appelle `elmb.lnk` (au lieu de `elmb.vbs`) ; `uninstall`
  supprime ce raccourci et `Tools\elmb`.
- `install` vérifie le probe puis lance `enable` dans le même processus ; il
  n'invoque plus `powershell.exe`.
- Log écrit en UTF-8 sans BOM (PowerShell 5.1 `Out-File -Encoding utf8` en
  mettait un) ; fins de ligne CRLF sur Windows comme `Out-File`, horodatage
  local identique `yyyy-MM-dd HH:mm:ss`.
- Dossier Démarrage résolu par `SHGetKnownFolderPath(FOLDERID_Startup)` comme
  `[Environment]::GetFolderPath('Startup')` (redirections de profil gérées).
- `elmb` sans argument fait `enable` (comme `enable_elmb.ps1` seul).
- Migration : `install` supprime l'ancien `elmb.vbs` du Démarrage et les anciens
  `.ps1` de `Tools\elmb` ; `uninstall` retire aussi `elmb.vbs`. Les deux
  lanceurs ne peuvent plus coexister.
- `install` copie l'exécutable courant (même renommé) vers `elmb.exe` ; si
  `elmb-runner.exe` manque à côté, il avertit sur stderr et crée le raccourci
  vers `elmb.exe enable` (fenêtre console possible).
- Les handles physiques sont détruits par `DestroyPhysicalMonitors` à la fin de
  la vie de `WindowsDdc` (l'original les laissait au processus) ; COM est
  initialisé/désinitialisé proprement.
- Un échec de `EnumDisplayMonitors` ou de `GetPhysicalMonitorsFromHMONITOR` sur
  un HMONITOR est ignoré comme dans `ddc.ps1` au lieu de faire échouer toute
  l'énumération.

## Quirks préservés

- `probe` avec des moniteurs mais aucun qui répond `0xEE` sort en code 2 et
  affiche encore « enable_elmb.ps1 cannot help ».
- `install` n'avorte que sur ce cas (code 2) ; avec zéro moniteur physique, il
  installe quand même (comportement d'origine).
- Un moniteur qui ne répond pas aux lectures DDC est ignoré à partir du 4e
  essai ; les autres sont traités.
- Le sleep de 3 s après le 15e échec est exécuté (boucle d'origine).
- Un seul moniteur physique par `HMONITOR` est lu (comme `GetPhysicalMonitorsFromHMONITOR`
  appelé avec une entrée dans `ddc.ps1`).

## Vérifications

- `cargo test` : 15 passed, 0 failed.
- `cargo clippy --all-targets -- -D warnings` : OK (cible Linux).
- `cargo clippy --target x86_64-pc-windows-gnu --all-targets -- -D warnings` : OK.
- `cargo build --release --target x86_64-pc-windows-gnu` : OK
  (`elmb.exe` / `elmb-runner.exe`, sous-systèmes console/GUI vérifiés).

Non testé : exécution réelle sur Windows et validation matérielle DDC/CI (un
seul moniteur validé par le dépôt d'origine, ASUS ROG Swift PG27AQWP-W) ; le
raccourci COM n'a pas pu être exercé ici.

## Transition

- Les scripts PowerShell d'origine (`ddc.ps1`, `enable_elmb.ps1`, `probe.ps1`,
  `install.ps1`) sont supprimés du dépôt ; le README documente la CLI Rust
  (`elmb probe|enable|install|uninstall`, `elmb-runner.exe`).
