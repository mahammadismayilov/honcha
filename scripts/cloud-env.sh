# Source this file: . scripts/cloud-env.sh
# All paths are within the task's existing isolated workspace.
export CARGO_HOME=/workspace/.cargo
export RUSTUP_HOME=/workspace/.rustup
export PATH="/workspace/toolbin:/workspace/tools/bin:/workspace/.cargo/bin:/workspace/system/usr/bin:$PATH"
export PKG_CONFIG_PATH=/workspace/system/usr/lib/x86_64-linux-gnu/pkgconfig
export LIBRARY_PATH=/workspace/system/usr/lib/x86_64-linux-gnu
export LD_LIBRARY_PATH="/workspace/system/usr/lib/x86_64-linux-gnu${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export XWIN_CACHE_DIR=/workspace/.xwin
export MESA_SHADER_CACHE_DIR=/workspace/.mesa-cache
export VK_DRIVER_FILES=/workspace/system/usr/share/vulkan/icd.d/lvp_icd.json
export OPENCOPPER_DATA_DIR="${OPENCOPPER_DATA_DIR:-/workspace/opencopper-local-data}"
