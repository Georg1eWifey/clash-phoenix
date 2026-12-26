use crate::utils::dirs::{self, PathBufExec as _};
use anyhow::{Result, bail};
use phoenix_logging::{Type, logging};
use std::path::{Component, Path, PathBuf};
use tokio::fs;
use tokio::io::AsyncWriteExt as _;
use tristr::alias::String;

#[derive(Debug)]
pub struct IconInfo {
    pub name: String,
    /// Tells apart the pictures one icon had over time. Empty when there was none.
    pub previous_t: String,
    pub current_t: String,
}

fn normalize_icon_segment(name: &str) -> Result<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains("..") {
        bail!("invalid icon cache file name");
    }

    let mut components = Path::new(trimmed).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(trimmed.into()),
        _ => bail!("invalid icon cache file name"),
    }
}

fn ensure_icon_cache_target(icon_cache_dir: &Path, file_name: &str) -> Result<PathBuf> {
    let icon_path = icon_cache_dir.join(file_name);
    let is_direct_child =
        icon_path.parent().is_some_and(|parent| parent == icon_cache_dir) && icon_path.starts_with(icon_cache_dir);

    if !is_direct_child {
        bail!("invalid icon cache file name");
    }

    Ok(icon_path)
}

fn normalized_text_prefix(content: &[u8]) -> std::string::String {
    let content = content.trim_prefix(&[0xEF, 0xBB, 0xBF]);
    let start = content
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(content.len());
    let end = content.len().min(start.saturating_add(2048));
    let prefix = &content[start..end];
    std::string::String::from_utf8_lossy(prefix).to_ascii_lowercase()
}

fn looks_like_html(content: &[u8]) -> bool {
    let prefix = normalized_text_prefix(content);
    prefix.starts_with("<!doctype html") || prefix.starts_with("<html") || prefix.starts_with("<head")
}

fn looks_like_svg(content: &[u8]) -> bool {
    let prefix = normalized_text_prefix(content);
    prefix.starts_with("<svg")
        || ((prefix.starts_with("<?xml") || prefix.starts_with("<!doctype svg")) && prefix.contains("<svg"))
}

fn is_supported_icon_content(content: &[u8]) -> bool {
    if looks_like_html(content) {
        return false;
    }

    image::load_from_memory(content).is_ok() || looks_like_svg(content)
}

pub async fn download_icon_cache(url: &str, name: &str) -> Result<PathBuf> {
    let icon_cache_dir = dirs::app_home_dir()?.join("icons").join("cache");
    let icon_name = normalize_icon_segment(name)?;
    let icon_path = ensure_icon_cache_target(&icon_cache_dir, icon_name.as_str())?;

    if icon_path.exists() {
        return Ok(icon_path);
    }

    if !icon_cache_dir.exists() {
        fs::create_dir_all(&icon_cache_dir).await?;
    }

    let temp_name = format!("{icon_name}.downloading");
    let temp_path = ensure_icon_cache_target(&icon_cache_dir, temp_name.as_str())?;

    let response = reqwest::get(url).await?;
    let response = response.error_for_status()?;
    let content = response.bytes().await?;

    if !is_supported_icon_content(&content) {
        let _ = temp_path.remove_if_exists().await;
        bail!("Downloaded content is not a valid image: {url}");
    }

    {
        let mut file = match fs::File::create(&temp_path).await {
            Ok(file) => file,
            Err(_) => {
                if icon_path.exists() {
                    return Ok(icon_path);
                }
                bail!("Failed to create temporary file");
            }
        };
        file.write_all(content.as_ref()).await?;
        file.flush().await?;
    }

    if !icon_path.exists() {
        match fs::rename(&temp_path, &icon_path).await {
            Ok(_) => {}
            Err(_) => {
                let _ = temp_path.remove_if_exists().await;
                if icon_path.exists() {
                    return Ok(icon_path);
                }
            }
        }
    } else {
        let _ = temp_path.remove_if_exists().await;
    }

    Ok(icon_path)
}

pub async fn copy_icon_file(file_path: &Path, icon_info: &IconInfo) -> Result<PathBuf> {
    let icon_name = normalize_icon_segment(icon_info.name.as_str())?;
    let current_t = normalize_icon_segment(icon_info.current_t.as_str())?;
    let previous_t = if icon_info.previous_t.trim().is_empty() {
        None
    } else {
        Some(normalize_icon_segment(icon_info.previous_t.as_str())?)
    };

    let icon_dir = dirs::app_home_dir()?.join("icons");
    if !icon_dir.exists() {
        fs::create_dir_all(&icon_dir).await?;
    }

    let ext: String = match file_path.extension() {
        Some(e) => e.to_string_lossy().into(),
        None => "ico".into(),
    };

    let dest_file_name = format!("{icon_name}-{current_t}.{ext}");
    let dest_path = ensure_icon_cache_target(&icon_dir, dest_file_name.as_str())?;

    if file_path.exists() {
        if let Some(previous_t) = previous_t {
            let previous_png = ensure_icon_cache_target(&icon_dir, format!("{icon_name}-{previous_t}.png").as_str())?;
            previous_png.remove_if_exists().await.unwrap_or_default();
            let previous_ico = ensure_icon_cache_target(&icon_dir, format!("{icon_name}-{previous_t}.ico").as_str())?;
            previous_ico.remove_if_exists().await.unwrap_or_default();
        }

        logging!(
            debug,
            Type::Cmd,
            "copying icon file: {} -> {}",
            file_path.display(),
            dest_path.display()
        );

        match fs::copy(file_path, &dest_path).await {
            Ok(_) => Ok(dest_path),
            Err(err) => Err(err.into()),
        }
    } else {
        bail!("file not found")
    }
}
