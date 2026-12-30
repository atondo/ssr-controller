#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
fn has_nvidia_module(proc_modules: &str) -> bool {
    proc_modules.lines().any(|line| {
        matches!(
            line.split_whitespace().next(),
            Some("nvidia" | "nvidia_drm" | "nvidia_modeset" | "nvidia_uvm" | "nouveau")
        )
    })
}

#[cfg(target_os = "linux")]
fn should_disable_dmabuf(has_override: bool, proc_modules: &str) -> bool {
    !has_override && has_nvidia_module(proc_modules)
}

fn main() {
    #[cfg(target_os = "linux")]
    {
        let has_override = std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_some();
        let proc_modules = std::fs::read_to_string("/proc/modules").unwrap_or_default();
        if should_disable_dmabuf(has_override, &proc_modules) {
            // SAFETY: In Rust 2024 set_var is unsafe. This is safe at the start of main,
            // before ssr_controller_lib::run() creates WebKit or worker threads.
            #[allow(unused_unsafe)] // Rust 2021 does not make set_var unsafe yet.
            unsafe {
                std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1")
            };
        }
    }
    ssr_controller_lib::run();
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::{has_nvidia_module, should_disable_dmabuf};

    #[test]
    fn explicit_override_prevents_disabling_dmabuf() {
        assert!(!should_disable_dmabuf(true, "nvidia 1 0"));
    }

    #[test]
    fn nvidia_modules_disable_dmabuf() {
        for module in ["nvidia", "nvidia_drm", "nouveau"] {
            assert!(has_nvidia_module(&format!("{module} 1 0")));
            assert!(should_disable_dmabuf(false, &format!("{module} 1 0")));
        }
    }

    #[test]
    fn non_nvidia_modules_keep_dmabuf_enabled() {
        for modules in ["i915 1 0", "amdgpu 1 0", "my_nvidia_fake 1 0"] {
            assert!(!has_nvidia_module(modules));
            assert!(!should_disable_dmabuf(false, modules));
        }
    }
}
