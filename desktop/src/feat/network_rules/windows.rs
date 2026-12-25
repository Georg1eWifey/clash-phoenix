use anyhow::Result;
use std::{ffi::c_void, mem::DropGuard};
use windows::Win32::{
    Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA, HANDLE, WIN32_ERROR},
    NetworkManagement::IpHelper::{
        CancelMibChangeNotify2, GetAdaptersAddresses, GetIfEntry2, IF_TYPE_PPP, IF_TYPE_PROP_VIRTUAL,
        IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL, IP_ADAPTER_ADDRESSES_LH, MIB_IF_ROW2, MIB_IPINTERFACE_ROW,
        MIB_NOTIFICATION_TYPE, NotifyIpInterfaceChange,
    },
    Networking::{
        NetworkListManager::{INetworkListManager, NLM_ENUM_NETWORK_CONNECTED, NetworkListManager},
        WinSock::AF_UNSPEC,
    },
    System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize},
};
use windows::core::GUID;

fn physical_adapters() -> Result<Vec<GUID>> {
    let mut size = 15 * 1024u32;
    loop {
        // Keep the list and all its variable-sized tails aligned and alive until traversal finishes.
        let mut buffer =
            vec![IP_ADAPTER_ADDRESSES_LH::default(); (size as usize).div_ceil(size_of::<IP_ADAPTER_ADDRESSES_LH>())];
        let mut next = buffer.as_mut_ptr();
        let result =
            unsafe { GetAdaptersAddresses(AF_UNSPEC.0.into(), Default::default(), None, Some(next), &mut size) };
        match WIN32_ERROR(result) {
            ERROR_BUFFER_OVERFLOW => continue,
            ERROR_NO_DATA => return Ok(Vec::new()),
            error => error.ok()?,
        }
        let mut ids = Vec::new();
        while let Some(adapter) = unsafe { next.as_ref() } {
            next = adapter.Next;
            if matches!(
                adapter.IfType,
                IF_TYPE_PROP_VIRTUAL | IF_TYPE_TUNNEL | IF_TYPE_SOFTWARE_LOOPBACK | IF_TYPE_PPP
            ) {
                continue;
            }
            // Virtual Ethernet (including TAP) can report the same IfType as a wired NIC.
            let mut row = MIB_IF_ROW2 {
                InterfaceLuid: adapter.Luid,
                ..Default::default()
            };
            unsafe { GetIfEntry2(&mut row) }.ok()?;
            const HARDWARE_INTERFACE: u8 = 1;
            if row.InterfaceAndOperStatusFlags._bitfield & HARDWARE_INTERFACE != 0 {
                ids.push(row.InterfaceGuid);
            }
        }
        return Ok(ids);
    }
}

pub(super) fn connected() -> Result<Vec<String>> {
    let physical = physical_adapters()?;
    // All COM objects live and drop on this blocking thread, before its apartment is uninitialized.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _com = DropGuard::new((), |()| CoUninitialize());
        let manager: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
        let networks = manager.GetNetworks(NLM_ENUM_NETWORK_CONNECTED)?;
        let mut names = Vec::new();
        loop {
            let mut item = [None];
            networks.Next(&mut item, None)?;
            let [Some(network)] = item else { break };
            let connections = network.GetNetworkConnections()?;
            loop {
                let mut item = [None];
                connections.Next(&mut item, None)?;
                let [Some(connection)] = item else { break };
                if physical.contains(&connection.GetAdapterId()?) {
                    names.push(String::from_utf16(&network.GetName()?)?);
                    break;
                }
            }
        }
        Ok(names)
    }
}

unsafe extern "system" fn changed(_: *const c_void, _: *const MIB_IPINTERFACE_ROW, _: MIB_NOTIFICATION_TYPE) {
    super::INTERFACE_CHANGED.notify_one();
}

pub(super) struct Monitor(HANDLE);

// The opaque registration can be cancelled on any thread except the callback itself.
unsafe impl Send for Monitor {}

impl Monitor {
    pub(super) fn start() -> Result<Self> {
        let mut handle = HANDLE::default();
        unsafe { NotifyIpInterfaceChange(AF_UNSPEC, Some(changed), None, false, &mut handle) }.ok()?;
        Ok(Self(handle))
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = unsafe { CancelMibChangeNotify2(self.0) };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires a connected physical network and reads local network metadata"]
    fn enumerate_connected_networks() -> anyhow::Result<()> {
        let _monitor = super::Monitor::start()?;
        let names = super::connected()?;
        assert!(!names.is_empty());
        assert!(names.iter().all(|name| !name.is_empty()));
        Ok(())
    }
}
