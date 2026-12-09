use windows::{
    Win32::System::Recovery::{RESTART_NO_REBOOT, RegisterApplicationRestart},
    core::PWSTR,
};

/// 让程序自己跑在独显上。
///
/// 系统默认会把这个级别的桌面程序丢给核显，DXGI 枚举适配器时第一块就是核显，
/// 于是 GPU 一直在核显上。这里把本 exe 写进系统的“图形性能首选项”
/// （`HKCU\Software\Microsoft\DirectX\UserGpuPreferences`，等同于在
/// 设置 → 系统 → 屏幕 → 显示卡 里给程序选“高性能”），DXGI 就会优先拿独显。
/// 必须在建窗口、建 D3D 设备之前调用，这样本次启动就生效。
fn prefer_high_performance_gpu() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let name = exe.to_string_lossy().to_string();
    let Ok((key, _)) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .create_subkey(r"Software\Microsoft\DirectX\UserGpuPreferences")
    else {
        return;
    };
    // 2 = 高性能（独显），0/1 分别是系统决定和省电
    let _ = key.set_value(&name, &"GpuPreference=2;");
}

pub fn init() -> anyhow::Result<()> {
    prefer_high_performance_gpu();

    unsafe { RegisterApplicationRestart(PWSTR::null(), RESTART_NO_REBOOT)? }

    Ok(())
}
