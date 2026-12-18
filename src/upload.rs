use std::{
    fs,
    path::{Component, Path},
};

use axum::{
    extract::{Path as AxumPath, State},
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
};
use image::{ImageFormat, ImageReader};

use crate::{AppError, AppState, db::Attachment};

pub struct IncomingUpload {
    pub bytes: Vec<u8>,
    pub original_name: String,
    pub content_type: String,
}

fn safe_name(name: &str) -> String {
    let mut output = String::new();
    for character in name.chars() {
        if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
            output.push(character);
        } else {
            output.push('_');
        }
    }
    if output.is_empty() {
        "upload".into()
    } else {
        output
    }
}

fn available_name(directory: &Path, desired: &str) -> String {
    if !directory.join(desired).exists() {
        return desired.to_owned();
    }
    let path = Path::new(desired);
    let stem = path
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("upload");
    let extension = path
        .extension()
        .and_then(|name| name.to_str())
        .map(|name| format!(".{name}"))
        .unwrap_or_default();
    for collision in 2.. {
        let candidate = format!("{stem}-{collision}{extension}");
        if !directory.join(&candidate).exists() {
            return candidate;
        }
    }
    unreachable!()
}

pub fn save_profile_picture(
    uploads_dir: &Path,
    user_id: i64,
    bytes: &[u8],
) -> Result<String, String> {
    let image = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| "invalid image".to_owned())?
        .decode()
        .map_err(|_| "invalid image".to_owned())?;
    let thumbnail = image.thumbnail(256, 256).to_rgb8();
    let directory = uploads_dir.join("profiles");
    fs::create_dir_all(&directory).map_err(|_| "could not create upload directory".to_owned())?;
    let filename = format!("{user_id}.jpg");
    thumbnail
        .save_with_format(directory.join(&filename), ImageFormat::Jpeg)
        .map_err(|_| "could not save profile picture".to_owned())?;
    Ok(format!("profiles/{filename}"))
}

pub fn save_uploads(
    uploads_dir: &Path,
    message_id: i64,
    uploads: &[IncomingUpload],
) -> Result<Vec<Attachment>, String> {
    if uploads.is_empty() {
        return Ok(Vec::new());
    }
    let directory = uploads_dir.join(message_id.to_string());
    fs::create_dir_all(&directory).map_err(|_| "could not create upload directory".to_owned())?;

    let mut attachments = Vec::with_capacity(uploads.len());
    for upload in uploads {
        let original_name = Path::new(&upload.original_name)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("upload");
        let stored_name = available_name(&directory, &safe_name(original_name));
        fs::write(directory.join(&stored_name), &upload.bytes)
            .map_err(|_| "could not save upload".to_owned())?;
        let preview_filename = if upload.content_type.starts_with("image/") {
            let image = ImageReader::new(std::io::Cursor::new(&upload.bytes))
                .with_guessed_format()
                .map_err(|_| "invalid image".to_owned())?
                .decode()
                .map_err(|_| "invalid image".to_owned())?;
            let preview_stem = Path::new(&stored_name)
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("image");
            let preview_name = available_name(&directory, &format!("{preview_stem}-preview.jpg"));
            image
                .thumbnail(1200, 1200)
                .to_rgb8()
                .save_with_format(directory.join(&preview_name), ImageFormat::Jpeg)
                .map_err(|_| "could not save image preview".to_owned())?;
            Some(preview_name)
        } else {
            None
        };
        attachments.push(Attachment {
            filename: stored_name,
            original_name: original_name.to_owned(),
            content_type: upload.content_type.clone(),
            preview_filename,
        });
    }

    Ok(attachments)
}

pub fn save_reaction_emoji(uploads_dir: &Path, name: &str, bytes: &[u8]) -> Result<String, String> {
    let image = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| "invalid image".to_owned())?
        .decode()
        .map_err(|_| "invalid image".to_owned())?;
    let directory = uploads_dir.join("reactions");
    fs::create_dir_all(&directory).map_err(|_| "could not create reaction directory".to_owned())?;
    let filename = format!("{:032x}-{name}.png", rand::random::<u128>());
    image
        .thumbnail(128, 128)
        .to_rgba8()
        .save_with_format(directory.join(&filename), ImageFormat::Png)
        .map_err(|_| "could not save reaction".to_owned())?;
    Ok(filename)
}

pub fn delete_uploads(uploads_dir: &Path, message_id: i64) {
    let _ = fs::remove_dir_all(uploads_dir.join(message_id.to_string()));
}

pub async fn serve(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    AxumPath(path): AxumPath<String>,
) -> Result<Response, AppError> {
    let user = crate::auth::current_user(&state, &headers)
        .await?
        .ok_or_else(AppError::unauthorized)?;
    if user.role != "admin" && user.role != "standard" {
        return Err(AppError::unauthorized());
    }
    let relative = Path::new(&path);
    if relative
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(AppError::not_found());
    }

    let file_path = state.upload_dir.join(relative);
    let bytes = tokio::fs::read(&file_path).await.map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            AppError::not_found()
        } else {
            AppError::internal("could not read upload")
        }
    })?;
    let content_type = mime_guess::from_path(&file_path)
        .first_or_octet_stream()
        .to_string();
    let disposition = if content_type.starts_with("image/") || content_type.starts_with("video/") {
        "inline"
    } else {
        "attachment"
    };
    let filename = relative
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("upload");
    let content_disposition = format!("{disposition}; filename=\"{filename}\"");

    let mut response = bytes.into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&content_type)
            .map_err(|_| AppError::internal("invalid upload type"))?,
    );
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&content_disposition)
            .map_err(|_| AppError::internal("invalid upload name"))?,
    );
    response.headers_mut().insert(
        header::HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_names_are_human_readable_and_collision_safe() {
        let directory =
            std::env::temp_dir().join(format!("cheep-uploads-{}", rand::random::<u128>()));
        let uploads = [
            IncomingUpload {
                bytes: b"first".to_vec(),
                original_name: "notes.txt".into(),
                content_type: "text/plain".into(),
            },
            IncomingUpload {
                bytes: b"second".to_vec(),
                original_name: "notes.txt".into(),
                content_type: "text/plain".into(),
            },
        ];
        let saved = save_uploads(&directory, 42, &uploads).unwrap();
        assert_eq!(saved[0].filename, "notes.txt");
        assert_eq!(saved[1].filename, "notes-2.txt");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn custom_reactions_preserve_alpha_transparency() {
        let directory =
            std::env::temp_dir().join(format!("cheep-react-{}/", rand::random::<u128>()));
        let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 40, 60, 0]));
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut png, ImageFormat::Png)
            .unwrap();
        let filename = save_reaction_emoji(&directory, "clear", png.get_ref()).unwrap();
        assert!(filename.ends_with(".png"));
        let saved = image::open(directory.join("reactions").join(filename))
            .unwrap()
            .to_rgba8();
        assert_eq!(saved.get_pixel(0, 0)[3], 0);
        fs::remove_dir_all(directory).unwrap();
    }
}
