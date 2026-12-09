use std::path::Path;

use windows::core::{IUnknown, HSTRING, PWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IBindCtx, CLSCTX_ALL,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, FOS_ALLOWMULTISELECT,
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};

struct ComGuard(bool);

impl ComGuard {
    fn enter() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        // Only uninitialize when this call initialized COM (not on RPC_E_CHANGED_MODE).
        Self(hr.is_ok())
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

fn shell_item_path(item: &IShellItem) -> Option<String> {
    unsafe {
        let pwstr: PWSTR = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0 as *const _));
        path
    }
}

pub fn pick_folder(initial: Option<&Path>) -> Option<String> {
    let _com = ComGuard::enter();
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None::<&IUnknown>, CLSCTX_ALL).ok()?;
        let opts = dialog.GetOptions().ok()?;
        dialog
            .SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
            .ok()?;
        if let Some(dir) = initial.filter(|d| d.exists()) {
            let wide = HSTRING::from(dir.as_os_str());
            if let Ok(item) =
                SHCreateItemFromParsingName::<_, _, IShellItem>(&wide, None::<&IBindCtx>)
            {
                let _ = dialog.SetFolder(&item);
            }
        }
        dialog.Show(None).ok()?;
        let item = dialog.GetResult().ok()?;
        shell_item_path(&item)
    }
}

pub fn pick_files() -> Vec<String> {
    let _com = ComGuard::enter();
    unsafe {
        let Ok(dialog) =
            CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None::<&IUnknown>, CLSCTX_ALL)
        else {
            return Vec::new();
        };
        let Ok(opts) = dialog.GetOptions() else {
            return Vec::new();
        };
        if dialog
            .SetOptions(opts | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM)
            .is_err()
        {
            return Vec::new();
        }
        if dialog.Show(None).is_err() {
            return Vec::new();
        }
        let Ok(array) = dialog.GetResults() else {
            return Vec::new();
        };
        let count = array.GetCount().unwrap_or(0);
        let mut paths = Vec::with_capacity(count as usize);
        for i in 0..count {
            if let Ok(item) = array.GetItemAt(i) {
                if let Some(path) = shell_item_path(&item) {
                    paths.push(path);
                }
            }
        }
        paths
    }
}
