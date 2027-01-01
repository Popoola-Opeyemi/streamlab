use crate::errors::{ApiError, ApiResult};
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::{
    net::IpAddr,
    path::Path,
    sync::{Arc, Mutex},
};
use streamlab_core::{PublishMode, VideoMetadata};

#[derive(Clone)]
pub(crate) struct Store(Arc<Mutex<Connection>>);

pub(crate) struct Record {
    pub id: i64,
    pub filename: String,
    pub camera_name: String,
    pub media_key: String,
    pub thumbnail: String,
    pub metadata: VideoMetadata,
    pub mode: PublishMode,
    pub path: String,
    pub compatibility_conversion: bool,
    pub convert_audio: bool,
}

impl Record {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get("id")?,
            filename: row.get("filename")?,
            camera_name: row.get("camera_name")?,
            media_key: row.get("stored_filename")?,
            thumbnail: row.get("thumbnail_path")?,
            path: row.get("path")?,
            metadata: VideoMetadata {
                duration_seconds: row.get("duration_seconds")?,
                width: row.get("width")?,
                height: row.get("height")?,
                fps: row.get("fps")?,
                video_codec: row.get("video_codec")?,
                audio_codec: row.get("audio_codec")?,
                size_bytes: row.get("size_bytes")?,
            },
            mode: if row.get::<_, String>("mode")? == "continuous" {
                PublishMode::Continuous
            } else {
                PublishMode::OnDemand
            },
            compatibility_conversion: row.get("compatibility_conversion")?,
            convert_audio: row.get("convert_audio")?,
        })
    }
}

impl Store {
    pub async fn open(path: &Path) -> anyhow::Result<Self> {
        let path = path.to_owned();
        tokio::task::spawn_blocking(move || -> anyhow::Result<Self> {
            let conn = Connection::open(path)?;
            match conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? {
                0 => conn.execute_batch(include_str!("schema.sql"))?,
                1 => (),
                v => anyhow::bail!("Unsupported database version {v}"),
            }
            Ok(Self(Arc::new(Mutex::new(conn))))
        })
        .await?
    }

    async fn run<T: Send + 'static>(
        &self,
        op: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> ApiResult<T> {
        let db = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let mut conn = db.lock().map_err(ApiError::internal)?;
            op(&mut conn).map_err(ApiError::internal)
        })
        .await
        .map_err(ApiError::internal)?
    }

    pub async fn list(&self) -> ApiResult<Vec<Record>> {
        self.run(|conn| {
            let mut stmt = conn.prepare("SELECT * FROM videos ORDER BY id")?;
            let rows = stmt.query_map([], Record::read)?;
            rows.collect()
        })
        .await
    }

    pub async fn get(&self, id: i64) -> ApiResult<Record> {
        self.run(move |conn| {
            conn.query_row("SELECT * FROM videos WHERE id=?", [id], Record::read)
                .optional()
        })
        .await?
        .ok_or_else(ApiError::not_found)
    }

    pub async fn insert(
        &self,
        key: String,
        filename: String,
        m: VideoMetadata,
    ) -> ApiResult<Record> {
        self.run(move |conn| {
            let name = Path::new(&filename).file_stem().unwrap_or_default().to_string_lossy();
            conn.query_row("INSERT INTO videos
                (filename,camera_name,stored_filename,thumbnail_path,duration_seconds,width,height,fps,video_codec,audio_codec,size_bytes)
                VALUES (?,?,?,?,?,?,?,?,?,?,?) RETURNING *",
                params![filename,name.as_ref(),key,format!("{key}.jpg"),m.duration_seconds,m.width,m.height,m.fps,m.video_codec,m.audio_codec,m.size_bytes],
                Record::read)
        }).await
    }

    pub async fn update(&self, record: Record, mode: PublishMode) -> ApiResult<Record> {
        let mode = match mode {
            PublishMode::Continuous => "continuous",
            PublishMode::OnDemand => "on_demand",
        };
        self.run(move |conn| conn.query_row("UPDATE videos SET filename=?,camera_name=?,mode=?,compatibility_conversion=?,convert_audio=?,updated_at=CURRENT_TIMESTAMP WHERE id=? RETURNING *",
                params![record.filename,record.camera_name,mode,record.compatibility_conversion,record.convert_audio,record.id], Record::read)).await
    }

    pub async fn delete(&self, record: &Record) -> ApiResult<()> {
        let id = record.id;
        self.run(move |conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "INSERT INTO pending_deletions SELECT stored_filename FROM videos WHERE id=?",
                [id],
            )?;
            tx.execute("DELETE FROM videos WHERE id=?", [id])?;
            tx.commit()
        })
        .await
    }

    pub async fn pending_deletions(&self) -> ApiResult<Vec<String>> {
        self.run(|conn| {
            let mut stmt = conn.prepare("SELECT media_key FROM pending_deletions")?;
            let rows = stmt.query_map([], |row| row.get(0))?;
            rows.collect()
        })
        .await
    }

    pub async fn finish_deletion(&self, key: &str) -> ApiResult<()> {
        let key = key.to_owned();
        self.run(move |conn| {
            conn.execute("DELETE FROM pending_deletions WHERE media_key=?", [key])
        })
        .await?;
        Ok(())
    }

    pub async fn advertised_host(&self) -> ApiResult<Option<IpAddr>> {
        self.run(|conn| {
            conn.query_row("SELECT advertised_host FROM settings", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()
        })
        .await?
        .map(|host| host.parse().map_err(ApiError::internal))
        .transpose()
    }

    pub async fn set_advertised_host(&self, host: IpAddr) -> ApiResult<()> {
        self.run(move |conn| {
            conn.execute(
                "INSERT OR REPLACE INTO settings VALUES (1,?)",
                [host.to_string()],
            )
        })
        .await?;
        Ok(())
    }
}
