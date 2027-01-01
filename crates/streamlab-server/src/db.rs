use super::*;
use rusqlite::{Connection, OptionalExtension, Row, params};
use std::sync::Mutex;
use streamlab_core::{PublishMode, VideoMetadata};
use tempfile::TempPath;

pub(crate) struct Database(Mutex<Connection>);

pub(crate) struct Camera {
    pub id: i64,
    pub filename: String,
    pub camera_name: String,
    pub thumbnail: PathBuf,
    pub spec: StreamSpec,
}

impl Camera {
    fn read(row: &Row<'_>, root: &std::path::Path) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get("id")?,
            filename: row.get("filename")?,
            camera_name: row.get("camera_name")?,
            thumbnail: root.join("thumbnails").join(row.get::<_, String>("thumbnail_path")?),
            spec: StreamSpec {
                input: root.join("videos").join(row.get::<_,String>("stored_filename")?),
                path: row.get("path")?,
                metadata: VideoMetadata {
                    duration_seconds: row.get("duration_seconds")?,
                    width: row.get("width")?, height: row.get("height")?,
                    fps: row.get("fps")?, video_codec: row.get("video_codec")?,
                    audio_codec: row.get("audio_codec")?, size_bytes: row.get("size_bytes")?,
                },
                mode: if row.get::<_,String>("mode")? == "continuous" { PublishMode::Continuous } else { PublishMode::OnDemand },
                compatibility_conversion: row.get("compatibility_conversion")?,
                convert_audio: row.get("convert_audio")?,
            }
        })
    }
}

impl Database {
    pub async fn open(root: PathBuf) -> anyhow::Result<Self> {
        tokio::task::spawn_blocking(move || -> anyhow::Result<Self> {
            let conn = Connection::open(root.join("streamlab.db"))?;
            if conn.query_row("PRAGMA user_version", [], |r| r.get::<_,i64>(0))? == 0 {
                conn.execute_batch(include_str!("schema.sql"))?;
            }
            Ok(Self(Mutex::new(conn)))
        }).await?
    }
}

impl AppState {
    pub(crate) async fn db<T: Send + 'static>(&self, op: impl FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static) -> Result<T> {
        let state = self.clone();
        tokio::task::spawn_blocking(move || {
            let conn = state.db.0.lock().expect("SQLite mutex poisoned");
            op(&conn)
        }).await.map_err(Error::internal)?.map_err(Error::internal)
    }

    pub(crate) async fn cameras(&self) -> Result<Vec<Camera>> {
        let root = self.config.engine.data_dir.clone();
        self.db(move |conn| {
            let mut stmt = conn.prepare("SELECT * FROM videos ORDER BY id")?;
            let rows = stmt.query_map([], |r| Camera::read(r,&root))?;
            rows.collect()
        }).await
    }

    pub(crate) async fn camera(&self,id:i64) -> Result<Camera> {
        let root = self.config.engine.data_dir.clone();
        self.db(move |conn| conn.query_row("SELECT * FROM videos WHERE id=?",[id],|r| Camera::read(r,&root)).optional()).await?.ok_or_else(Error::missing)
    }

    pub(crate) async fn insert(&self, filename:String, source:TempPath, thumb:TempPath, m:VideoMetadata) -> Result<Camera> {
        let root = self.config.engine.data_dir.clone();
        // Keep both cleanup guards inside the blocking operation even if HTTP disconnects.
        self.db(move |conn| {
            let stored = source.file_name().unwrap().to_string_lossy();
            let jpeg = thumb.file_name().unwrap().to_string_lossy();
            let name = std::path::Path::new(&filename).file_stem().unwrap_or_default().to_string_lossy();
            let camera = conn.query_row("INSERT INTO videos
                (filename,camera_name,stored_filename,thumbnail_path,duration_seconds,width,height,fps,video_codec,audio_codec,size_bytes)
                VALUES (?,?,?,?,?,?,?,?,?,?,?) RETURNING *",
                params![filename,name.as_ref(),stored.as_ref(),jpeg.as_ref(),m.duration_seconds,m.width,m.height,m.fps,m.video_codec,m.audio_codec,m.size_bytes],
                |r| Camera::read(r,&root))?;
            source.keep().map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
            thumb.keep().map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
            Ok(camera)
        }).await
    }

    pub(crate) async fn host(&self) -> Result<String> {
        let bind = self.config.engine.rtsp_host;
        Ok(self.db(|conn| conn.query_row("SELECT advertised_host FROM settings", [], |r| r.get::<_,String>(0)).optional()).await?
            .unwrap_or_else(|| if bind.is_unspecified() {"127.0.0.1".into()} else {bind.to_string()}))
    }
}
