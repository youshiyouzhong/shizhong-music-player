use std::{env, path::PathBuf, process::Command};

use anyhow::{Context as _, Result};
use vergen::{Build, Emitter};

/// 把 `res/app.rc` 里的图标编进 exe：GPUI 的 Windows 后端在注册窗口类时
/// `LoadImageW(module, 1, IMAGE_ICON, ..)`，取的就是资源 ID 1。
fn embed_windows_icon() -> Result<()> {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }

    println!("cargo:rerun-if-changed=res/app.rc");
    println!("cargo:rerun-if-changed=res/app-icon.ico");

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?);
    let out_dir = PathBuf::from(env::var("OUT_DIR")?);
    let res_path = out_dir.join("app.res");

    let Some(rc) = find_resource_compiler() else {
        println!("cargo:warning=找不到 rc.exe，跳过 exe 图标嵌入");
        return Ok(());
    };

    let output = Command::new(&rc)
        .current_dir(manifest.join("res"))
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg("app.rc")
        .output()
        .with_context(|| format!("failed to run {}", rc.display()))?;

    if !output.status.success() {
        anyhow::bail!(
            "rc.exe failed: {}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }

    println!("cargo:rustc-link-arg={}", res_path.display());
    Ok(())
}

fn find_resource_compiler() -> Option<PathBuf> {
    let sdk_bin = PathBuf::from(env::var_os("ProgramFiles(x86)")?)
        .join("Windows Kits")
        .join("10")
        .join("bin");

    let mut versions: Vec<PathBuf> = std::fs::read_dir(sdk_bin)
        .ok()?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    // 目录名是版本号，倒序取最新的那个
    versions.sort();
    versions.reverse();

    for version in versions {
        for arch in ["x64", "x86"] {
            let candidate = version.join(arch).join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

fn read_or_create_file(path: &str) -> Result<String> {
    std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .and_then(std::io::read_to_string)
        .with_context(|| format!("failed to read or create file '{path}'"))
}

fn option_env(var: &str) -> Option<Result<String>> {
    println!("cargo:rerun-if-env-changed={var}");
    Some(std::env::var(var))
        .filter(|res| !matches!(res, Err(std::env::VarError::NotPresent)))
        .map(|res| res.with_context(|| format!("invalid environment variable '{var}'")))
}

fn version_id_from_git() -> Result<String> {
    println!("cargo:rerun-if-changed=.git/logs/HEAD");
    let git = std::process::Command::new("git")
        .arg("--git-dir=.git")
        .args(["rev-parse", "HEAD"])
        .output()
        .context("failed to run git: is it installed?")?;
    if git.status.success()
        && let output = git.stdout.trim_ascii_end()
        && output.iter().all(u8::is_ascii_hexdigit)
        && let Ok(sha) = std::str::from_utf8(output)
    {
        Ok(sha[..7].to_owned())
    } else {
        anyhow::bail!(
            "git returned an error: `git rev-parse HEAD` exited with {}\
            \n== stdout ==\n{}\n== stderr ==\n{}",
            git.status,
            String::from_utf8_lossy(&git.stdout),
            String::from_utf8_lossy(&git.stderr),
        );
    }
}

fn main() -> Result<()> {
    // set build time information
    let build = Build::builder()
        .build_timestamp(true)
        .use_local(false)
        .build();

    Emitter::default().add_instructions(&build)?.emit()?;

    // read env
    let envfile = read_or_create_file(".env")?;
    println!("cargo:rerun-if-changed=.env");
    dotenvy::from_read(envfile.as_bytes())?;
    let mut vars = dotenvy::from_read_iter(envfile.as_bytes());
    while let Some((key, _)) = vars.next().transpose()? {
        println!("cargo:rustc-env={key}={}", std::env::var(&key)?);
    }

    // generate translations
    let path: PathBuf = env::var("CARGO_MANIFEST_DIR")
        .expect("CARGO_MANIFEST_DIR is not set")
        .into();

    cntp_i18n_gen::generate_default(&path);

    embed_windows_icon()?;

    // prefer env over file, default to `dev`. fails if non-utf8 or io fails
    let channel = option_env("HUMMINGBIRD_RELEASE_CHANNEL").unwrap_or_else(|| {
        let channel = read_or_create_file("package/RELEASE_CHANNEL")?;
        println!("cargo:rerun-if-changed=package/RELEASE_CHANNEL");
        Ok(channel.trim_ascii_end().to_owned())
    });

    println!(
        "cargo:rustc-env=HUMMINGBIRD_CHANNEL={}",
        channel.as_deref().unwrap_or("dev")
    );

    // get parenthesized version id based on channel kind
    channel.and_then(|kind| {
        let id = option_env("HUMMINGBIRD_VERSION_ID");
        let (suffix, mut id) = match &*kind {
            "" | "dev" => ("-dev", id.unwrap_or_else(version_id_from_git)?),
            "stable" => ("", id.unwrap_or_else(|| Ok("release".to_owned()))?),
            "flake" => ("-flake", id.context("nix didn't provide git sha")??),
            other => anyhow::bail!("invalid release channel '{other}'"),
        };
        if !id.is_empty() {
            id = format!(" ({id})");
        }
        println!(
            "cargo:rustc-env=HUMMINGBIRD_VERSION_STRING={}{suffix}{id}",
            std::env::var("CARGO_PKG_VERSION")?,
        );
        Ok(())
    })
}
