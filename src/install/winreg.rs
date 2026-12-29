//! Native Win32 registry and service helpers for the installer (replaces shelling out to reg.exe / sc.exe).
use crate::*;

fn reg_err(op: &str, key: &str, name: &str, rc: u32) -> String {
    let os = std::io::Error::from_raw_os_error(rc as i32);
    let mut e = if name.is_empty() { format!("reg {op} {key}: {os}") } else { format!("reg {op} {key} /v {name}: {os}") };
    if is_ifeo_mutation(op, key) {
        e.push('\n');
        e.push_str(ifeo_refusal_hint());
    }
    e
}

pub(crate) fn reg_create_key(key: &str) -> Result<(), String> {
    i18n::reg::create_key(key).map_err(|rc| reg_err("add", key, "", rc))
}

pub(crate) fn reg_add_str(key: &str, name: &str, data: &str) -> Result<(), String> {
    i18n::reg::set_str_err(key, name, data, false).map_err(|rc| reg_err("add", key, name, rc))
}

pub(crate) fn reg_add_none(key: &str, name: &str) -> Result<(), String> {
    i18n::reg::set_none_err(key, name).map_err(|rc| reg_err("add", key, name, rc))
}

pub(crate) fn reg_add_dword(key: &str, name: &str, data: u32) -> Result<(), String> {
    i18n::reg::set_dword_err(key, name, data).map_err(|rc| reg_err("add", key, name, rc))
}

pub(crate) fn reg_add_typed(key: &str, name: &str, ty: &str, data: &str) -> Result<(), String> {
    match ty {
        "REG_SZ" => reg_add_str(key, name, data),
        "REG_EXPAND_SZ" => i18n::reg::set_str_err(key, name, data, true).map_err(|rc| reg_err("add", key, name, rc)),
        "REG_DWORD" => {
            let v: u32 = data.parse().map_err(|_| format!("reg add {key} /v {name}: invalid DWORD '{data}'"))?;
            reg_add_dword(key, name, v)
        }
        _ => run("reg", &["add", key, "/v", name, "/t", ty, "/d", data, "/f"]),
    }
}

pub(crate) fn reg_del_val(key: &str, name: &str) -> Result<(), String> {
    i18n::reg::delete_existing_value(key, name).map(|_| ()).map_err(|rc| reg_err("delete", key, name, rc))
}

pub(crate) fn reg_del_tree(key: &str) -> Result<(), String> {
    i18n::reg::delete_tree(key).map_err(|rc| reg_err("delete", key, "", rc))
}

pub(crate) fn svc_config_start(name: &str, mode: &str) -> Result<(), String> {
    i18n::svc::set_start_err(name, mode)
        .map_err(|rc| format!("sc config {name} start= {mode}: {}", std::io::Error::from_raw_os_error(rc as i32)))
}
