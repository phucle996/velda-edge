use std::sync::Arc;
use tokio::sync::watch;

use crate::capability::{Direction, PluginCapability, SupportedProtocols};
use crate::error::PluginError;
use crate::task::TaskHandle;

pub(crate) mod health_probe;
pub(crate) mod log_exporter;
pub(crate) mod metrics_exporter;
pub(crate) mod trace_exporter;

pub use health_probe::{HealthProbeConfig, HealthProbePlugin, HealthState};
pub use log_exporter::{LogExporterConfig, LogExporterPlugin};
pub use metrics_exporter::{MetricsExporterConfig, MetricsExporterPlugin};
pub use trace_exporter::{TraceExporterConfig, TraceExporterPlugin};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackgroundPlane {
    #[default]
    Shadow,
    Management,
}

pub trait BackgroundPlugin: Send + Sync {
    fn id(&self) -> &str;

    fn spawn_task(
        self: Arc<Self>,
        handle: &TaskHandle,
        shutdown: watch::Receiver<bool>,
    ) -> Option<tokio::task::JoinHandle<()>>;

    #[inline(always)]
    fn plane(&self) -> BackgroundPlane {
        BackgroundPlane::Shadow
    }

    #[inline(always)]
    fn capability(&self) -> PluginCapability {
        PluginCapability::default()
    }

    #[inline(always)]
    fn supported_protocols(&self) -> SupportedProtocols {
        SupportedProtocols::empty()
    }

    #[inline(always)]
    fn direction(&self) -> Direction {
        Direction::Background
    }

    fn task_weight(&self) -> u8;

    #[inline(always)]
    fn etp_ids(&self) -> Vec<&str> {
        Vec::new()
    }

    #[inline(always)]
    fn attach_etp(&self, _instance: &velda_etp::EtpInstance) -> Result<(), PluginError> {
        Ok(())
    }

    #[inline(always)]
    fn health_state(&self) -> Option<&HealthState> {
        None
    }

    #[inline(always)]
    fn attach_worker_heartbeats(&self, _heartbeats: Arc<velda_core::WorkerHeartbeats>) {}

    #[inline(always)]
    fn mgmt_config_fingerprint(&self) -> u64 {
        0
    }
}

#[inline]
pub fn owns_kind(kind: &str) -> bool {
    matches!(
        kind,
        "health_probe" | "log_exporter" | "metrics_exporter" | "trace_exporter"
    )
}

pub fn task_descriptor(config: &crate::config::PluginConfig) -> crate::task::PluginTaskDescriptor {
    use crate::task::{PluginTaskDescriptor, TaskPlane};
    match config.kind.as_str() {
        "health_probe" => PluginTaskDescriptor {
            is_custom: false,
            is_background_phase: true,
            plane: TaskPlane::Supervisor,
            code_weight: 1,
            input_weight: 0,
        },
        "metrics_exporter" => PluginTaskDescriptor {
            is_custom: false,
            is_background_phase: true,
            plane: TaskPlane::Shadow,
            code_weight: 40,
            input_weight: 0,
        },
        "trace_exporter" => PluginTaskDescriptor {
            is_custom: false,
            is_background_phase: true,
            plane: TaskPlane::Shadow,
            code_weight: 50,
            input_weight: 0,
        },
        "log_exporter" => PluginTaskDescriptor {
            is_custom: false,
            is_background_phase: true,
            plane: TaskPlane::Shadow,
            code_weight: 80,
            input_weight: 0,
        },
        _ => PluginTaskDescriptor::default(),
    }
}

pub(crate) fn instantiate(
    config: &crate::config::PluginConfig,
) -> Result<Arc<dyn BackgroundPlugin>, PluginError> {
    match config.kind.as_str() {
        "health_probe" => {
            let probe = HealthProbePlugin::from_config(config)?;
            Ok(Arc::new(probe))
        }
        "log_exporter" => {
            let exporter = LogExporterPlugin::from_config(config)?;
            Ok(Arc::new(exporter))
        }
        "metrics_exporter" => {
            let exporter = MetricsExporterPlugin::from_config(config)?;
            Ok(Arc::new(exporter))
        }
        "trace_exporter" => {
            let exporter = TraceExporterPlugin::from_config(config)?;
            Ok(Arc::new(exporter))
        }
        other => Err(PluginError::Config(format!(
            "Unsupported background plugin kind '{other}' for plugin '{}'",
            config.id
        ))),
    }
}
