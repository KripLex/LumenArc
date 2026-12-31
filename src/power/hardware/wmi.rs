use anyhow::{Context, Result, ensure};
use std::{collections::BTreeMap, rc::Rc};
use windows::{
    Win32::System::{
        Com::*,
        Ole::*,
        Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE},
        Variant::*,
        Wmi::*,
    },
    core::{BSTR, PCWSTR, w},
};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
pub(super) struct Panel {
    pub value: u32,
    pub levels: Vec<u32>,
    service: IWbemServices,
    instance: String,
    method_path: BSTR,
    // Last field drops after every proxy on this thread.
    _apartment: Rc<Apartment>,
}
fn field(o: &IWbemClassObject, k: PCWSTR) -> Result<VARIANT> {
    let mut v = VARIANT::default();
    unsafe { o.Get(k, 0, &mut v, None, None)? };
    Ok(v)
}
fn query(s: &IWbemServices, query: &str) -> Result<BTreeMap<String, IWbemClassObject>> {
    let rows = unsafe {
        s.ExecQuery(
            &"WQL".into(),
            &query.into(),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY | WBEM_FLAG_ENSURE_LOCATABLE,
            None,
        )?
    };
    let mut out = BTreeMap::new();
    for _ in 0..32 {
        let mut o = [None];
        let mut n = 0;
        let hr = unsafe { rows.Next(1500, &mut o, &mut n) };
        ensure!(hr.0 != WBEM_S_TIMEDOUT.0, "WMI 查询超时");
        hr.ok()?;
        let [Some(item)] = o else { break };
        let key = BSTR::try_from(&field(&item, w!("InstanceName"))?)?
            .to_string()
            .to_ascii_uppercase();
        ensure!(out.insert(key, item).is_none(), "WMI 返回重复的屏幕实例");
    }
    Ok(out)
}
fn levels(v: &VARIANT) -> Result<Vec<u32>> {
    ensure!(v.vt() == (VT_ARRAY | VT_UI1));
    // Only read a one-dimensional array of bytes while its VARIANT is alive.
    unsafe {
        let p = v.Anonymous.Anonymous.Anonymous.parray;
        ensure!(!p.is_null() && SafeArrayGetDim(p) == 1 && SafeArrayGetElemsize(p) == 1);
        let lo = SafeArrayGetLBound(p, 1)?;
        let hi = SafeArrayGetUBound(p, 1)?;
        ensure!((0..256).contains(&hi.saturating_sub(lo)));
        let mut out = Vec::new();
        for i in lo..=hi {
            let mut b = 0u8;
            SafeArrayGetElement(p, &i, (&mut b as *mut u8).cast())?;
            if b <= 100 {
                out.push(b.into())
            }
        }
        ensure!(!out.is_empty());
        Ok(out)
    }
}
const READ: &str = "SELECT * FROM WmiMonitorBrightness WHERE Active = TRUE";
fn no_provider(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<windows::core::Error>()
        .is_some_and(|e| {
            let code = e.code().0;
            code == WBEM_E_INVALID_CLASS.0 || code == WBEM_E_INVALID_NAMESPACE.0
        })
}

pub(super) fn panels() -> Result<BTreeMap<String, Panel>> {
    match discover() {
        Err(e) if no_provider(&e) => Ok(BTreeMap::new()),
        other => other,
    }
}

fn discover() -> Result<BTreeMap<String, Panel>> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let guard = Rc::new(Apartment);
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let empty = BSTR::new();
        let service = locator.ConnectServer(
            &"ROOT\\WMI".into(),
            &empty,
            &empty,
            &empty,
            WBEM_FLAG_CONNECT_USE_MAX_WAIT.0,
            &empty,
            None,
        )?;
        CoSetProxyBlanket(
            &service,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            None,
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )?;
        let mut methods = query(
            &service,
            "SELECT * FROM WmiMonitorBrightnessMethods WHERE Active = TRUE",
        )?;
        let mut result = BTreeMap::new();
        for (instance, row) in query(&service, READ)? {
            let Some(m) = methods.remove(&instance) else {
                continue;
            };
            let method_path = BSTR::try_from(&field(&m, w!("__PATH"))?)?;
            let value = u32::try_from(&field(&row, w!("CurrentBrightness"))?)?;
            let levels = levels(&field(&row, w!("Level"))?)?;
            let key = instance
                .rsplit_once('_')
                .map_or(instance.as_str(), |v| v.0)
                .to_owned();
            ensure!(!result.contains_key(&key), "无法唯一识别 WMI 内屏");
            result.insert(
                key,
                Panel {
                    value,
                    levels,
                    service: service.clone(),
                    instance,
                    method_path,
                    _apartment: guard.clone(),
                },
            );
        }
        Ok(result)
    }
}
#[cfg(test)]
#[test]
fn only_absent_provider_allows_empty_discovery() {
    let err = |code| {
        anyhow::Error::new(windows::core::Error::from_hresult(windows::core::HRESULT(
            code,
        )))
    };
    assert!(no_provider(&err(WBEM_E_INVALID_CLASS.0)));
    assert!(no_provider(&err(WBEM_E_INVALID_NAMESPACE.0)));
    assert!(!no_provider(&err(WBEM_E_ACCESS_DENIED.0)));
    assert!(!no_provider(&anyhow::anyhow!("WMI 查询超时")));
}

impl Panel {
    pub(super) fn parameters(&self, value: u32) -> Result<IWbemClassObject> {
        unsafe {
            let mut class = None;
            self.service.GetObject(
                &"WmiMonitorBrightnessMethods".into(),
                WBEM_GENERIC_FLAG_TYPE(0),
                None,
                Some(&mut class),
                None,
            )?;
            let mut args = None;
            class.context("缺少亮度接口")?.GetMethod(
                w!("WmiSetBrightness"),
                0,
                &mut args,
                std::ptr::null_mut(),
            )?;
            let params = args.context("缺少亮度参数")?.SpawnInstance(0)?;
            params.Put(w!("Timeout"), 0, &VARIANT::from(0i32), 0)?;
            params.Put(w!("Brightness"), 0, &VARIANT::from(u8::try_from(value)?), 0)?;
            Ok(params)
        }
    }
    pub fn set(&self, value: u32) -> Result<u32> {
        let params = self.parameters(value)?;
        unsafe {
            let mut response = None;
            self.service.ExecMethod(
                &self.method_path,
                &"WmiSetBrightness".into(),
                WBEM_GENERIC_FLAG_TYPE(0),
                None,
                &params,
                Some(&mut response),
                None,
            )?;
            if let Some(out) = response
                && let Ok(code) = field(&out, w!("ReturnValue"))
                && let Ok(status) = u32::try_from(&code)
            {
                ensure!(status == 0);
            }
        }
        let mut got = self.read()?;
        for _ in 0..2 {
            if got == value {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
            got = self.read()?;
        }
        Ok(got)
    }
    pub fn read(&self) -> Result<u32> {
        let rows = query(&self.service, READ)?;
        let value = u32::try_from(&field(
            rows.get(&self.instance).context("屏幕已断开")?,
            w!("CurrentBrightness"),
        )?)?;
        ensure!(value <= 100);
        Ok(value)
    }
}
