//! Background operations on immutable dependency snapshots.
use gana_assets::{AssetRegistry, DiskDependencyIndex};
use std::path::PathBuf;
use std::sync::{mpsc, Arc};

pub enum Outcome {
    Exported(PathBuf),
    Impact(String),
}

pub struct DependencyJob {
    result: mpsc::Receiver<Result<Outcome, String>>,
    exporting: bool,
}

impl DependencyJob {
    fn start(
        exporting: bool,
        work: impl FnOnce() -> Result<Outcome, String> + Send + 'static,
    ) -> Result<Self, String> {
        let (sender, result) = mpsc::channel();
        std::thread::Builder::new()
            .name("gana-dependency-snapshot".into())
            .spawn(move || {
                let _ = sender.send(work());
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { result, exporting })
    }

    pub fn export(registry: Arc<AssetRegistry>, path: PathBuf) -> Result<Self, String> {
        Self::start(true, move || {
            registry.save_dependency_index(&path)?;
            Ok(Outcome::Exported(path))
        })
    }

    pub fn inspect(path: PathBuf, source: String) -> Result<Self, String> {
        Self::start(false, move || {
            let mut index = DiskDependencyIndex::open(&path)?;
            let id = index
                .find(&source)?
                .ok_or("Source is absent from this snapshot")?;
            let affected = index.affected_by_many([id])?;
            let mut report = format!("Source: {source}\nAffected assets ({})", affected.len());
            for id in affected.iter().take(50) {
                report.push_str(&format!("\n{}", index.source(*id)?));
            }
            if affected.len() > 50 {
                report.push_str("\nAdditional entries omitted.");
            }
            Ok(Outcome::Impact(report))
        })
    }

    pub fn poll(&self) -> Option<Result<Outcome, String>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("Dependency worker stopped".into())),
        }
    }

    pub fn exporting(&self) -> bool {
        self.exporting
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait(job: DependencyJob) -> Result<Outcome, String> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(result) = job.poll() {
                return result;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn background_export_and_inspection_use_the_captured_snapshot() {
        let path = std::env::temp_dir().join(format!("gana-dependency-job-{}", std::process::id()));
        let mut registry = AssetRegistry::default();
        let texture = registry.register("texture.png").unwrap();
        let model = registry.register("model.gltf").unwrap();
        registry.set_dependencies(model, &[texture]).unwrap();
        let mut registry = Arc::new(registry);
        let job = DependencyJob::export(Arc::clone(&registry), path.clone()).unwrap();
        assert!(job.exporting());
        Arc::make_mut(&mut registry)
            .set_dependencies(model, &[])
            .unwrap();
        assert!(matches!(wait(job).unwrap(), Outcome::Exported(p) if p == path));
        let inspect = DependencyJob::inspect(path.clone(), "texture.png".into()).unwrap();
        assert!(!inspect.exporting());
        let result = wait(inspect).unwrap();
        assert!(matches!(result, Outcome::Impact(report) if report.contains("model.gltf")));
        assert!(wait(DependencyJob::inspect(path.clone(), "missing".into()).unwrap()).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
