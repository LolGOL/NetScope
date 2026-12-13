use super::{Adapter, Counter, Direction, Interface, Route, SourceError};
use std::{
    collections::HashMap,
    mem::{MaybeUninit, offset_of},
    net::{Ipv4Addr, Ipv6Addr},
    ptr::{self, NonNull},
    slice,
};
use windows_sys::Win32::{
    Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_INVALID_DATA, ERROR_NO_DATA, ERROR_NOT_FOUND},
    NetworkManagement::{IpHelper::*, Ndis::*},
    Networking::WinSock::{
        ADDRESS_FAMILY, AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ADDRESS,
    },
};

struct MibTable<T>(NonNull<T>);

impl<T> MibTable<T> {
    fn read(
        operation: &'static str,
        get: impl FnOnce(*mut *mut T) -> u32,
    ) -> Result<Self, SourceError> {
        let mut table = ptr::null_mut();
        let code = get(&mut table);
        if code != 0 {
            return Err(error(operation, code));
        }
        NonNull::new(table)
            .map(Self)
            .ok_or_else(|| error(operation, ERROR_INVALID_DATA))
    }

    // The offset must identify the flexible array in this Windows table and count
    // must be the entry count returned by the same call.
    unsafe fn rows<R>(&self, offset: usize, count: u32) -> &[R] {
        unsafe { slice::from_raw_parts(self.0.as_ptr().byte_add(offset).cast(), count as usize) }
    }
}

impl<T> Drop for MibTable<T> {
    fn drop(&mut self) {
        // Successful IP Helper table queries transfer ownership to this guard.
        unsafe { FreeMibTable(self.0.as_ptr().cast()) };
    }
}

pub(super) fn interfaces() -> Result<Vec<Interface>, SourceError> {
    let table = MibTable::read("GetIfTable2", |out| unsafe { GetIfTable2(out) })?;
    // The typed offset preserves the alignment of the variable-length table.
    let rows = unsafe {
        table.rows::<MIB_IF_ROW2>(
            offset_of!(MIB_IF_TABLE2, Table),
            (*table.0.as_ptr()).NumEntries,
        )
    };
    Ok(rows.iter().map(interface).collect())
}

fn interface(row: &MIB_IF_ROW2) -> Interface {
    let guid = row.InterfaceGuid;
    let id = format!(
        "{:08x}-{:04x}-{:04x}-{:016x}",
        guid.data1,
        guid.data2,
        guid.data3,
        u64::from_be_bytes(guid.data4),
    );
    // IP Helper initialized the LUID union. HardwareInterface is the first bit.
    let luid = unsafe { row.InterfaceLuid.Value }.to_string();
    let hardware = row.InterfaceAndOperStatusFlags._bitfield & 1 != 0;
    let kind = if hardware {
        "hardware"
    } else if matches!(row.Type, IF_TYPE_SOFTWARE_LOOPBACK | IF_TYPE_TUNNEL) {
        "software"
    } else {
        "non_hardware"
    };
    Interface {
        id: if guid.data1 == 0 && guid.data2 == 0 && guid.data3 == 0 && guid.data4 == [0; 8] {
            format!("luid-{luid}")
        } else {
            id
        },
        luid,
        index: row.InterfaceIndex,
        name: wide(&row.Alias),
        description: wide(&row.Description),
        interface_type: row.Type,
        kind,
        status: oper_status(row.OperStatus),
        mtu: (row.Mtu != 0).then_some(row.Mtu),
        receive_link_bps: link_speed(row.ReceiveLinkSpeed),
        transmit_link_bps: link_speed(row.TransmitLinkSpeed),
        receive: Direction {
            bytes: Counter(row.InOctets),
            unicast_packets: Counter(row.InUcastPkts),
            non_unicast_packets: Counter(row.InNUcastPkts),
            errors: Counter(row.InErrors),
            discards: Counter(row.InDiscards),
        },
        transmit: Direction {
            bytes: Counter(row.OutOctets),
            unicast_packets: Counter(row.OutUcastPkts),
            non_unicast_packets: Counter(row.OutNUcastPkts),
            errors: Counter(row.OutErrors),
            discards: Counter(row.OutDiscards),
        },
    }
}

fn link_speed(speed: u64) -> Option<Counter> {
    (speed != 0 && speed != u64::MAX).then_some(Counter(speed))
}

fn wide(value: &[u16]) -> String {
    String::from_utf16_lossy(value.split(|unit| *unit == 0).next().unwrap_or_default())
}

#[allow(non_upper_case_globals)]
fn oper_status(value: IF_OPER_STATUS) -> &'static str {
    match value {
        IfOperStatusUp => "up",
        IfOperStatusDown => "down",
        IfOperStatusTesting => "testing",
        IfOperStatusDormant => "dormant",
        IfOperStatusNotPresent => "not present",
        IfOperStatusLowerLayerDown => "lower layer down",
        _ => "unknown",
    }
}

pub(super) fn adapters() -> Result<Vec<Adapter>, SourceError> {
    const OPERATION: &str = "GetAdaptersAddresses";
    let mut size = 15 * 1024;
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_INCLUDE_ALL_INTERFACES;
    for _ in 0..3 {
        // The typed storage supplies the alignment required by IP Helper.
        let slots = (size as usize).div_ceil(size_of::<IP_ADAPTER_ADDRESSES_LH>());
        let mut buffer = vec![MaybeUninit::<IP_ADAPTER_ADDRESSES_LH>::uninit(); slots];
        let head = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // The buffer remains allocated while walking all lists returned by the API.
        let code = unsafe {
            GetAdaptersAddresses(u32::from(AF_UNSPEC), flags, ptr::null(), head, &mut size)
        };
        match code {
            0 => return unsafe { adapter_rows(head) },
            ERROR_NO_DATA => return Ok(Vec::new()),
            ERROR_BUFFER_OVERFLOW => {}
            _ => return Err(error(OPERATION, code)),
        }
    }
    Err(error(OPERATION, ERROR_BUFFER_OVERFLOW))
}

// All nodes and strings are owned by the successful GetAdaptersAddresses buffer.
unsafe fn adapter_rows(
    mut head: *const IP_ADAPTER_ADDRESSES_LH,
) -> Result<Vec<Adapter>, SourceError> {
    let mut result = Vec::new();
    while !head.is_null() {
        unsafe {
            if (*head.cast::<u32>() as usize) < size_of::<IP_ADAPTER_ADDRESSES_LH>() {
                return Err(error("GetAdaptersAddresses", ERROR_INVALID_DATA));
            }
            let row = &*head;
            let mut addresses = Vec::new();
            let mut dns_servers = Vec::new();
            let mut address = row.FirstUnicastAddress;
            let mut dns = row.FirstDnsServerAddress;
            while let Some(node) = address.as_ref() {
                addresses.extend(socket_address(&node.Address));
                address = node.Next;
            }
            while let Some(node) = dns.as_ref() {
                dns_servers.extend(socket_address(&node.Address));
                dns = node.Next;
            }
            result.push(Adapter {
                luid: row.Luid.Value.to_string(),
                name: if row.FriendlyName.is_null() {
                    String::new()
                } else {
                    let mut length = 0;
                    while *row.FriendlyName.add(length) != 0 {
                        length += 1;
                    }
                    String::from_utf16_lossy(slice::from_raw_parts(row.FriendlyName, length))
                },
                status: oper_status(row.OperStatus),
                addresses,
                dns_servers,
            });
            head = row.Next;
        }
    }
    Ok(result)
}

unsafe fn socket_address(socket: &SOCKET_ADDRESS) -> Option<String> {
    let length = usize::try_from(socket.iSockaddrLength).ok()?;
    let address = NonNull::new(socket.lpSockaddr)?.as_ptr();
    if length < size_of::<ADDRESS_FAMILY>() {
        return None;
    }
    // Read the family first and then only the concrete sockaddr supported by its size.
    unsafe {
        match address.cast::<ADDRESS_FAMILY>().read_unaligned() {
            AF_INET if length >= size_of::<SOCKADDR_IN>() => {
                Some(ipv4(address.cast::<SOCKADDR_IN>().read_unaligned()))
            }
            AF_INET6 if length >= size_of::<SOCKADDR_IN6>() => {
                Some(ipv6(address.cast::<SOCKADDR_IN6>().read_unaligned()))
            }
            _ => None,
        }
    }
}

fn ipv4(address: SOCKADDR_IN) -> String {
    Ipv4Addr::from(unsafe { address.sin_addr.S_un.S_addr }.to_ne_bytes()).to_string()
}

fn ipv6(address: SOCKADDR_IN6) -> String {
    let ip = Ipv6Addr::from(unsafe { address.sin6_addr.u.Byte });
    let scope = unsafe { address.Anonymous.sin6_scope_id };
    if scope == 0 {
        ip.to_string()
    } else {
        format!("{ip}%{scope}")
    }
}

pub(super) fn routes() -> Result<Vec<Route>, SourceError> {
    let table = match MibTable::read("GetIpForwardTable2", |out| unsafe {
        GetIpForwardTable2(AF_UNSPEC, out)
    }) {
        Err(SourceError {
            code: Some(ERROR_NOT_FOUND),
            ..
        }) => return Ok(Vec::new()),
        result => result?,
    };
    // The allocation returned by Windows contains NumEntries aligned route rows.
    let rows = unsafe {
        table.rows::<MIB_IPFORWARD_ROW2>(
            offset_of!(MIB_IPFORWARD_TABLE2, Table),
            (*table.0.as_ptr()).NumEntries,
        )
    };
    let mut metrics = HashMap::new();
    Ok(rows
        .iter()
        .filter_map(|row| {
            // IP Helper initializes the family discriminator and corresponding union member.
            let prefix = row.DestinationPrefix;
            let family = unsafe { prefix.Prefix.si_family };
            let (family_name, destination) = unsafe {
                match family {
                    AF_INET => ("IPv4", ipv4(prefix.Prefix.Ipv4)),
                    AF_INET6 => ("IPv6", ipv6(prefix.Prefix.Ipv6)),
                    _ => return None,
                }
            };
            let next_hop = unsafe {
                match row.NextHop.si_family {
                    AF_INET if row.NextHop.Ipv4.sin_addr.S_un.S_addr != 0 => {
                        Some(ipv4(row.NextHop.Ipv4))
                    }
                    AF_INET6 if row.NextHop.Ipv6.sin6_addr.u.Byte != [0; 16] => {
                        Some(ipv6(row.NextHop.Ipv6))
                    }
                    _ => None,
                }
            };
            let luid = unsafe { row.InterfaceLuid.Value };
            let interface_metric = *metrics
                .entry((luid, row.InterfaceIndex, family))
                .or_insert_with(|| {
                    let mut interface = MIB_IPINTERFACE_ROW {
                        Family: family,
                        InterfaceLuid: row.InterfaceLuid,
                        InterfaceIndex: row.InterfaceIndex,
                        ..Default::default()
                    };
                    (unsafe { GetIpInterfaceEntry(&mut interface) } == 0)
                        .then_some(interface.Metric)
                });
            Some(Route {
                family: family_name,
                destination,
                prefix_length: prefix.PrefixLength,
                next_hop,
                interface_luid: luid.to_string(),
                interface_index: row.InterfaceIndex,
                route_metric: row.Metric,
                interface_metric,
                is_default: prefix.PrefixLength == 0,
            })
        })
        .collect())
}

fn error(operation: &'static str, code: u32) -> SourceError {
    SourceError {
        operation,
        code: Some(code),
    }
}
