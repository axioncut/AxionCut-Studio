//! wgpu High-Performance GPU Context (DX12 / Metal / Vulkan) & VRAM Phase Arbiter.

use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum GpuError {
    #[error("no suitable GPU adapter found")]
    NoAdapter,
    #[error("GPU device creation failed: {0}")]
    DeviceRequest(String),
    #[error("VRAM budget exceeded: requested {requested_mb} MB, available {available_mb} MB")]
    VramBudgetExceeded { requested_mb: u64, available_mb: u64 },
    #[error("buffer map failed")]
    BufferMap,
    #[error("image encode error: {0}")]
    Encode(String),
    #[error("media I/O error: {0}")]
    Io(#[from] aethercut_io::IoError),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuAdapterInfo {
    pub name: String,
    pub backend: String,
    pub device_type: String,
    pub driver: String,
    pub driver_info: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GpuPhase {
    Idle,
    IngestAi,
    RenderExport,
}

/// Central VRAM budget tracker & phase lock preventing OOM on 6-8 GB GPUs (e.g. GTX 1660 Ti).
pub struct VramArbiter {
    budget_bytes: u64,
    allocated_bytes: AtomicU64,
    phase: Mutex<GpuPhase>,
}

impl VramArbiter {
    /// Default 3.4 GiB safe working budget for 6 GB VRAM GPUs (leaves OS/display headroom).
    pub const DEFAULT_BUDGET_BYTES: u64 = 3_400 * 1024 * 1024;

    pub fn new(budget_bytes: u64) -> Self {
        Self {
            budget_bytes,
            allocated_bytes: AtomicU64::new(0),
            phase: Mutex::new(GpuPhase::Idle),
        }
    }

    pub fn budget_bytes(&self) -> u64 {
        self.budget_bytes
    }

    pub fn allocated_bytes(&self) -> u64 {
        self.allocated_bytes.load(Ordering::Relaxed)
    }

    pub fn set_phase(&self, next: GpuPhase) {
        if let Ok(mut guard) = self.phase.lock() {
            *guard = next;
        }
    }

    pub fn current_phase(&self) -> GpuPhase {
        self.phase.lock().map(|g| *g).unwrap_or(GpuPhase::Idle)
    }

    pub fn try_reserve(&self, bytes: u64) -> Result<(), GpuError> {
        let mut cur = self.allocated_bytes.load(Ordering::Relaxed);
        loop {
            let next = cur.saturating_add(bytes);
            if next > self.budget_bytes {
                return Err(GpuError::VramBudgetExceeded {
                    requested_mb: bytes / (1024 * 1024),
                    available_mb: self.budget_bytes.saturating_sub(cur) / (1024 * 1024),
                });
            }
            match self.allocated_bytes.compare_exchange_weak(
                cur,
                next,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Ok(()),
                Err(actual) => cur = actual,
            }
        }
    }

    pub fn release(&self, bytes: u64) {
        self.allocated_bytes
            .try_update(Ordering::AcqRel, Ordering::Relaxed, |cur| {
                Some(cur.saturating_sub(bytes))
            })
            .ok();
    }
}

pub struct GpuContext {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter_info: GpuAdapterInfo,
    pub arbiter: VramArbiter,
}

static GPU_INIT_LOCK: Mutex<()> = Mutex::new(());

impl GpuContext {
    /// Initialize `wgpu` preferring discrete high-performance GPU (e.g. NVIDIA GTX 1660 Ti via DX12/Vulkan).
    pub fn new_high_performance(vram_budget_bytes: u64) -> Result<Self, GpuError> {
        // Serialize driver/instance initialization so concurrent threads never race inside Vulkan/DX12 ICDs.
        let _init_guard = GPU_INIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
            apply_limit_buckets: false,
        }))
        .map_err(|_| GpuError::NoAdapter)?;

        let info = adapter.get_info();
        let adapter_info = GpuAdapterInfo {
            name: info.name,
            backend: format!("{:?}", info.backend),
            device_type: format!("{:?}", info.device_type),
            driver: info.driver,
            driver_info: info.driver_info,
        };

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("aethercut_gpu_device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::Performance,
            ..Default::default()
        }))
        .map_err(|e| GpuError::DeviceRequest(e.to_string()))?;

        Ok(Self {
            device,
            queue,
            adapter_info,
            arbiter: VramArbiter::new(vram_budget_bytes),
        })
    }
}
