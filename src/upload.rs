use std::{
    fs,
    path::{Component, Path, PathBuf},
};

use axum::{
    body::Body,
    extract::{Path as AxumPath, State},
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
};
use image::{ImageFormat, ImageReader};
use tokio::io::AsyncWriteExt;
use tokio_util::io::ReaderStream;

use crate::{AppError, AppState, db::Attachment};

pub struct IncomingUpload {
    path: PathBuf,
    pub original_name: String,
    pub content_type: String,
}

pub struct IncomingUploads {
    directory: PathBuf,
    uploads: Vec<IncomingUpload>,
}

impl IncomingUploads {
    pub async fn new(uploads_dir: &Path) -> std::io::Result<Self> {
        let directory = uploads_dir
            .join(".incoming")
            .join(format!("{:032x}", rand::random::<u128>()));
        tokio::fs::create_dir_all(&directory).await?;
        Ok(Self {
            directory,
            uploads: Vec::new(),
        })
    }

    pub async fn add(
        &mut self,
        mut field: axum_extra::extract::multipart::Field,
        original_name: String,
        content_type: String,
    ) -> Result<(), String> {
        let path = self.directory.join(self.uploads.len().to_string());
        let mut file = tokio::fs::File::create(&path)
            .await
            .map_err(|error| error.to_string())?;
        let mut has_bytes = false;
        while let Some(chunk) = field.chunk().await.map_err(|error| error.to_string())? {
            file.write_all(&chunk)
                .await
                .map_err(|error| error.to_string())?;
            has_bytes = true;
        }
        file.flush().await.map_err(|error| error.to_string())?;
        drop(file);
        if has_bytes {
            self.uploads.push(IncomingUpload {
                path,
                original_name,
                content_type,
            });
        } else {
            let _ = tokio::fs::remove_file(path).await;
        }
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.uploads.is_empty()
    }

    #[cfg(test)]
    pub fn file_sizes(&self) -> std::io::Result<Vec<u64>> {
        self.uploads
            .iter()
            .map(|upload| fs::metadata(&upload.path).map(|metadata| metadata.len()))
            .collect()
    }
}

impl Drop for IncomingUploads {
    fn drop(&mut self) {
        let directory = self.directory.clone();
        if tokio::runtime::Handle::try_current().is_ok() {
            tokio::task::spawn_blocking(move || {
                let _ = fs::remove_dir_all(directory);
            });
        } else {
            let _ = fs::remove_dir_all(directory);
        }
    }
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
    let filename = format!("{user_id}-{:032x}.jpg", rand::random::<u128>());
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(directory.join(&filename))
        .map_err(|_| "could not save profile picture".to_owned())?;
    image::DynamicImage::ImageRgb8(thumbnail)
        .write_to(&mut file, ImageFormat::Jpeg)
        .map_err(|_| "could not save profile picture".to_owned())?;
    Ok(format!("profiles/{filename}"))
}

pub fn save_uploads(
    uploads_dir: &Path,
    message_id: i64,
    uploads: &IncomingUploads,
) -> Result<Vec<Attachment>, String> {
    if uploads.uploads.is_empty() {
        return Ok(Vec::new());
    }
    let directory = uploads_dir.join(message_id.to_string());
    fs::create_dir_all(&directory).map_err(|_| "could not create upload directory".to_owned())?;

    let mut attachments = Vec::with_capacity(uploads.uploads.len());
    for upload in &uploads.uploads {
        let original_name = Path::new(&upload.original_name)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("upload");
        let stored_name = available_name(&directory, &safe_name(original_name));
        fs::rename(&upload.path, directory.join(&stored_name))
            .map_err(|_| "could not save upload".to_owned())?;
        let preview_filename = if upload.content_type.starts_with("image/") {
            let image = ImageReader::open(directory.join(&stored_name))
                .map_err(|_| "invalid image".to_owned())?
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
        .map_err(|_| "invalid image".to_owned())?;
    let format = image.format().ok_or_else(|| "invalid image".to_owned())?;
    let dimensions = image
        .into_dimensions()
        .map_err(|_| "invalid image".to_owned())?;
    if dimensions.0 > 2048 || dimensions.1 > 2048 {
        return Err("reaction image is too large".to_owned());
    }
    let directory = uploads_dir.join("reactions");
    fs::create_dir_all(&directory).map_err(|_| "could not create reaction directory".to_owned())?;
    let id = rand::random::<u128>();
    let filename = if format == ImageFormat::Gif {
        let filename = format!("{id:032x}-{name}.gif");
        fs::write(directory.join(&filename), bytes)
            .map_err(|_| "could not save reaction".to_owned())?;
        filename
    } else {
        let image = image::load_from_memory_with_format(bytes, format)
            .map_err(|_| "invalid image".to_owned())?;
        let filename = format!("{id:032x}-{name}.png");
        image
            .thumbnail(128, 128)
            .to_rgba8()
            .save_with_format(directory.join(&filename), ImageFormat::Png)
            .map_err(|_| "could not save reaction".to_owned())?;
        filename
    };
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
    if relative.file_name().is_none()
        || relative
            .components()
            .next()
            .and_then(|component| match component {
                Component::Normal(name) => name.to_str(),
                _ => None,
            })
            == Some(".incoming")
    {
        return Err(AppError::not_found());
    }

    let file_path = state.upload_dir.join(relative);
    let file = tokio::fs::File::open(&file_path).await.map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            AppError::not_found()
        } else {
            eprintln!("could not open upload: {error}");
            AppError::internal("could not read upload")
        }
    })?;
    let length = file.metadata().await.map_err(|error| {
        eprintln!("could not read upload metadata: {error}");
        AppError::internal("could not read upload")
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

    let mut response = Body::from_stream(ReaderStream::new(file)).into_response();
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
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&length.len().to_string())
            .map_err(|_| AppError::internal("invalid upload size"))?,
    );
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=31536000, immutable"),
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

    #[tokio::test]
    async fn authenticated_uploads_are_privately_cached() {
        use std::{
            collections::HashMap,
            sync::{Arc, Mutex, RwLock},
        };

        let directory =
            std::env::temp_dir().join(format!("cheep-cache-{}", rand::random::<u128>()));
        fs::create_dir_all(&directory).unwrap();
        let db_path = directory.join("test.db");
        let db = rusqlite::Connection::open(&db_path).unwrap();
        db.execute_batch(
            "CREATE TABLE users (id INTEGER, name TEXT, username TEXT, password_hash TEXT,
                picture TEXT, role TEXT, email TEXT, deleted_at TEXT);
             CREATE TABLE sessions (id TEXT, user_id INTEGER, expires_at TEXT);
             INSERT INTO users VALUES (1, 'User', 'user', '', NULL, 'standard', 'user@example.test', NULL);
             INSERT INTO sessions VALUES ('test', 1, '2999-01-01');",
        )
        .unwrap();
        drop(db);

        let (post_messages, _) = tokio::sync::mpsc::channel(1);
        let (messages, _) = tokio::sync::broadcast::channel(1);
        let (thread_updates, _) = tokio::sync::broadcast::channel(1);
        let (shutdown, _) = tokio::sync::watch::channel(false);
        let state = AppState {
            db: crate::db::Database::open(&db_path).unwrap(),
            post_messages,
            emoji_catalog: Arc::new(RwLock::new(Arc::new(
                crate::reactions::EmojiCatalog::new(Vec::new()).unwrap(),
            ))),
            messages,
            thread_updates,
            shutdown,
            upload_dir: directory.clone(),
            secure_cookies: false,
            server_name: String::new(),
            login_attempts: Arc::new(Mutex::new(HashMap::new())),
            dummy_password_hash: String::new(),
            active_threads: Arc::new(Mutex::new(HashMap::new())),
            vapid_private_key: String::new(),
            vapid_public_key: String::new(),
            vapid_subject: String::new(),
            web_push_client: sad_web_push::HyperWebPushClient::new().unwrap(),
        };
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("cheep_session=test"),
        );

        for path in [
            "42/photo.jpg",
            "42/photo-preview.jpg",
            "profiles/1.jpg",
            "profiles/1-new.jpg",
            "reactions/new.png",
        ] {
            let file = directory.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"image").unwrap();
            let response = serve(State(state.clone()), headers.clone(), AxumPath(path.into()))
                .await
                .unwrap();
            assert_eq!(
                response.headers()[header::CACHE_CONTROL],
                "private, max-age=31536000, immutable"
            );
            assert_eq!(
                axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .unwrap(),
                "image"
            );
        }

        let unauthorized = serve(
            State(state.clone()),
            axum::http::HeaderMap::new(),
            AxumPath("42/photo.jpg".into()),
        )
        .await
        .unwrap_err()
        .into_response();
        assert_eq!(unauthorized.status(), axum::http::StatusCode::UNAUTHORIZED);
        assert!(!unauthorized.headers().contains_key(header::CACHE_CONTROL));
        let missing = serve(
            State(state.clone()),
            headers,
            AxumPath("missing.jpg".into()),
        )
        .await
        .unwrap_err()
        .into_response();
        assert_eq!(missing.status(), axum::http::StatusCode::NOT_FOUND);
        assert!(!missing.headers().contains_key(header::CACHE_CONTROL));
        drop(state);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn profile_picture_updates_use_distinct_paths_and_preserve_older_files() {
        let directory =
            std::env::temp_dir().join(format!("cheep-profile-{}", rand::random::<u128>()));
        fs::create_dir_all(directory.join("profiles")).unwrap();
        fs::write(directory.join("profiles/42.jpg"), b"legacy").unwrap();

        let image = image::RgbImage::from_pixel(2, 2, image::Rgb([20, 40, 60]));
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut png, ImageFormat::Png)
            .unwrap();
        let first = save_profile_picture(&directory, 42, png.get_ref()).unwrap();
        let first_bytes = fs::read(directory.join(&first)).unwrap();
        let replacement = image::RgbImage::from_pixel(2, 2, image::Rgb([200, 150, 100]));
        let mut replacement_png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(replacement)
            .write_to(&mut replacement_png, ImageFormat::Png)
            .unwrap();
        let second = save_profile_picture(&directory, 42, replacement_png.get_ref()).unwrap();

        assert_ne!(first, second);
        assert_eq!(fs::read(directory.join(&first)).unwrap(), first_bytes);
        assert!(image::open(directory.join(&second)).is_ok());
        assert_ne!(fs::read(directory.join(&second)).unwrap(), first_bytes);
        assert!(save_profile_picture(&directory, 42, b"invalid").is_err());
        assert_eq!(
            fs::read(directory.join("profiles/42.jpg")).unwrap(),
            b"legacy"
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn upload_names_are_human_readable_and_collision_safe() {
        let directory =
            std::env::temp_dir().join(format!("cheep-uploads-{}", rand::random::<u128>()));
        let incoming_directory = directory.join(".incoming").join("test");
        fs::create_dir_all(&incoming_directory).unwrap();
        fs::write(incoming_directory.join("0"), b"first").unwrap();
        fs::write(incoming_directory.join("1"), b"second").unwrap();
        let uploads = IncomingUploads {
            directory: incoming_directory.clone(),
            uploads: vec![
                IncomingUpload {
                    path: incoming_directory.join("0"),
                    original_name: "notes.txt".into(),
                    content_type: "text/plain".into(),
                },
                IncomingUpload {
                    path: incoming_directory.join("1"),
                    original_name: "notes.txt".into(),
                    content_type: "text/plain".into(),
                },
            ],
        };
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

    #[test]
    fn gif_reactions_are_preserved_as_animated_files() {
        let directory =
            std::env::temp_dir().join(format!("cheep-react-{}/", rand::random::<u128>()));
        let gif = [
            0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00,
            0x00, 0x00, 0xff, 0xff, 0xff, 0x21, 0xf9, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x2c,
            0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x02, 0x02, 0x44, 0x01, 0x00,
            0x3b,
        ];
        let filename = save_reaction_emoji(&directory, "loop", &gif).unwrap();
        assert!(filename.ends_with(".gif"));
        assert_eq!(
            fs::read(directory.join("reactions").join(filename)).unwrap(),
            gif
        );
        fs::remove_dir_all(directory).unwrap();
    }
}
