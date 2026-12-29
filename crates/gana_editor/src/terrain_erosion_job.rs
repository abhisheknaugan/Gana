//! Background connected terrain erosion, staged against a scene snapshot.
use gana_core::Scene;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, TryRecvError},
    Arc,
};

pub struct ErosionResult {
    pub scene: Scene,
    pub samples: usize,
    pub tiles: usize,
}

pub struct ErosionJob {
    source: Arc<Scene>,
    cancel: Arc<AtomicBool>,
    result: Receiver<Result<ErosionResult, String>>,
}

impl Drop for ErosionJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl ErosionJob {
    pub fn start(scene: &Scene, seed: u64) -> Result<Self, String> {
        let source = Arc::new(scene.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        let (sender, result) = mpsc::channel();
        let (snapshot, stop) = (Arc::clone(&source), Arc::clone(&cancel));
        std::thread::Builder::new()
            .name("gana-terrain-erosion".into())
            .spawn(move || {
                let result = (|| {
                    let ids = snapshot.connected_terrain_tiles(seed)?;
                    let mut scene = snapshot.as_ref().clone();
                    let result =
                        scene.erode_terrain_tiles_cancellable(&ids, Default::default(), || {
                            stop.load(Ordering::Acquire)
                        })?;
                    Ok(ErosionResult {
                        scene,
                        samples: result.report.changed_samples,
                        tiles: result.changed_objects.len(),
                    })
                })();
                let _ = sender.send(result);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            source,
            cancel,
            result,
        })
    }

    pub fn matches(&self, scene: &Scene) -> bool {
        self.source.as_ref() == scene
    }

    pub fn poll(&self) -> Result<Option<ErosionResult>, String> {
        match self.result.try_recv() {
            Ok(result) => result.map(Some),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err("Terrain erosion worker stopped".into()),
        }
    }
}
