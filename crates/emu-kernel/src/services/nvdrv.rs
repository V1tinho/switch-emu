//! `nvdrv` / `nvdrv:a` / `nvdrv:s` / `nvdrv:t` — driver da GPU NVIDIA.
//!
//! Comandos e layout dos ioctls conforme o cliente da libnx (`services/nv.c`,
//! `nvidia/ioctl/nvmap.c`, `nvidia/ioctl/nvhost-ctrl.c`); semântica do nvmap e
//! do nvhost-ctrl seguindo o Eden (GPL-3.0-or-later),
//! `src/core/hle/service/nvdrv/devices/nvmap.cpp` e `nvhost_ctrl.cpp`.
//!
//! Por enquanto: `/dev/nvmap` (registrar memória do processo para a GPU) e
//! `/dev/nvhost-ctrl` (syncpoints; como nada é enviado à GPU ainda, nenhum
//! fence fica pendente). Outros dispositivos param a emulação com mensagem.

use std::collections::BTreeMap;

use super::{Call, Outcome, Service};
use crate::Process;

/// Códigos de erro do driver (NvError, devolvidos junto com Result = 0).
pub const NV_SUCCESS: u32 = 0;
pub const NV_NOT_SUPPORTED: u32 = 2;
pub const NV_BAD_PARAMETER: u32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Device {
    NvMap,
    NvHostCtrl,
}

pub struct NvDrv {
    name: &'static str,
    fds: BTreeMap<u32, Device>,
    next_fd: u32,
    syncpoints: Vec<u32>,
}

impl NvDrv {
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            fds: BTreeMap::new(),
            next_fd: 1,
            syncpoints: vec![0; 192],
        }
    }

    /// Lê o buffer de entrada do ioctl (ponteiro X ou buffer A, "auto select").
    fn input(k: &mut Process, c: &Call, size: usize) -> Vec<u8> {
        let mut data = vec![0u8; size];
        let src = c
            .req
            .send_statics
            .iter()
            .find(|s| s.size > 0)
            .map(|s| (s.address, s.size))
            .or_else(|| {
                c.req
                    .send_buffers
                    .iter()
                    .find(|b| b.size > 0)
                    .map(|b| (b.address, b.size))
            });
        if let Some((addr, len)) = src {
            let n = size.min(len as usize);
            let _ = k.mem.read_privileged(addr, &mut data[..n]);
        }
        data
    }

    /// Escreve a saída do ioctl (ponteiro C ou buffer B).
    fn output(k: &mut Process, c: &Call, data: &[u8]) {
        let dst = c
            .req
            .recv_list
            .iter()
            .find(|r| r.size > 0 && r.address != 0)
            .map(|r| (r.address, r.size))
            .or_else(|| {
                c.req
                    .recv_buffers
                    .iter()
                    .find(|b| b.size > 0)
                    .map(|b| (b.address, b.size))
            });
        if let Some((addr, len)) = dst {
            let n = data.len().min(len as usize);
            let _ = k.mem.write_privileged(addr, &data[..n]);
        }
    }

    fn ioctl(
        &mut self,
        k: &mut Process,
        dev: Device,
        request: u32,
        data: &mut [u8],
    ) -> Result<u32, String> {
        let r32 = |d: &[u8], o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
        let w32 = |d: &mut [u8], o: usize, v: u32| d[o..o + 4].copy_from_slice(&v.to_le_bytes());
        let (ty, nr) = ((request >> 8) & 0xFF, request & 0xFF);
        let need = |n: usize| -> Result<(), String> {
            if data.len() < n {
                Err(format!("ioctl {request:#x} com argumento curto"))
            } else {
                Ok(())
            }
        };
        match (dev, ty, nr) {
            // NVMAP_IOC_CREATE { in u32 size; out u32 handle }
            (Device::NvMap, 1, 0x01) => {
                need(8)?;
                let size = r32(data, 0);
                if size == 0 {
                    return Ok(NV_BAD_PARAMETER);
                }
                let h = k.gpu.nvmap_create(size);
                w32(data, 4, h);
            }
            // NVMAP_IOC_FROM_ID { in u32 id; out u32 handle }
            (Device::NvMap, 1, 0x03) => {
                need(8)?;
                match k.gpu.nvmap_by_id(r32(data, 0)) {
                    Some((h, _)) => w32(data, 4, h),
                    None => return Ok(NV_BAD_PARAMETER),
                }
            }
            // NVMAP_IOC_ALLOC { handle, heapmask, flags, align, u8 kind, pad[7], u64 addr }
            (Device::NvMap, 1, 0x04) => {
                need(32)?;
                let addr = u64::from_le_bytes(data[24..32].try_into().unwrap());
                let Some(obj) = k.gpu.nvmap.get_mut(&r32(data, 0)) else {
                    return Ok(NV_BAD_PARAMETER);
                };
                obj.align = r32(data, 12);
                obj.kind = data[16];
                obj.addr = addr;
            }
            // NVMAP_IOC_FREE { handle; pad; out u64 refcount; out u32 size; out u32 flags }
            (Device::NvMap, 1, 0x05) => {
                need(24)?;
                let Some(obj) = k.gpu.nvmap.remove(&r32(data, 0)) else {
                    return Ok(NV_BAD_PARAMETER);
                };
                data[8..16].copy_from_slice(&obj.addr.to_le_bytes());
                w32(data, 16, obj.size);
                w32(data, 20, 0); // liberado
            }
            // NVMAP_IOC_PARAM { handle; param; out result }
            (Device::NvMap, 1, 0x09) => {
                need(12)?;
                let Some(obj) = k.gpu.nvmap.get(&r32(data, 0)) else {
                    return Ok(NV_BAD_PARAMETER);
                };
                let v = match r32(data, 4) {
                    1 => obj.size,
                    2 => obj.align,
                    3 => 0x4000_0000, // base: heap "carveout" (valor do Eden)
                    4 => 0,
                    5 => obj.kind as u32,
                    _ => return Ok(NV_BAD_PARAMETER),
                };
                w32(data, 8, v);
            }
            // NVMAP_IOC_GET_ID { out u32 id; in u32 handle }
            (Device::NvMap, 1, 0x0E) => {
                need(8)?;
                match k.gpu.nvmap.get(&r32(data, 4)) {
                    Some(obj) => {
                        let id = obj.id;
                        w32(data, 0, id);
                    }
                    None => return Ok(NV_BAD_PARAMETER),
                }
            }
            // NVHOST_IOCTL_CTRL_SYNCPT_READ { id; out value }
            (Device::NvHostCtrl, 0, 0x14) => {
                need(8)?;
                let v = *self.syncpoints.get(r32(data, 0) as usize).unwrap_or(&0);
                w32(data, 4, v);
            }
            // SYNCPT_INCR { id }
            (Device::NvHostCtrl, 0, 0x15) => {
                need(4)?;
                if let Some(s) = self.syncpoints.get_mut(r32(data, 0) as usize) {
                    *s = s.wrapping_add(1);
                }
            }
            // SYNCPT_WAIT, EVENT_WAIT, EVENT_WAIT_ASYNC, EVENT_REGISTER/UNREGISTER,
            // EVENT_SIGNAL: nenhum trabalho de GPU está pendente, então todo fence
            // já foi alcançado e as esperas terminam na hora.
            (Device::NvHostCtrl, 0, 0x16 | 0x1C | 0x1D | 0x1E | 0x1F | 0x20) => {}
            _ => {
                return Err(format!(
                    "ioctl {request:#010x} (tipo {ty:#x}, número {nr:#x}) do {dev:?} ainda não implementado"
                ));
            }
        }
        Ok(NV_SUCCESS)
    }
}

impl Service for NvDrv {
    fn name(&self) -> &str {
        self.name
    }

    fn call(&mut self, k: &mut Process, c: &mut Call) -> Outcome {
        match c.req.command_id {
            // Open(buffer A com o caminho) -> { u32 fd; u32 error }
            0 => {
                let buf = c.req.send_buffers.first().copied().unwrap_or_default();
                let path = k.read_c_string(buf.address, (buf.size as usize).min(0x100));
                let dev = match path.as_str() {
                    "/dev/nvmap" => Device::NvMap,
                    "/dev/nvhost-ctrl" => Device::NvHostCtrl,
                    _ => {
                        return Outcome::Unimplemented(format!(
                            "dispositivo \"{path}\" do nvdrv ainda não existe no emulador"
                        ));
                    }
                };
                let fd = self.next_fd;
                self.next_fd += 1;
                self.fds.insert(fd, dev);
                k.log
                    .push(format!("{}: Open(\"{path}\") = {fd}", self.name));
                c.resp.push_u32(fd);
                c.resp.push_u32(NV_SUCCESS);
            }
            // Ioctl(u32 fd, u32 request) -> u32 error
            1 => {
                let (fd, request) = (c.req.u32_at(0), c.req.u32_at(4));
                let Some(&dev) = self.fds.get(&fd) else {
                    c.resp.push_u32(NV_BAD_PARAMETER);
                    return Outcome::Reply;
                };
                let size = ((request >> 16) & 0x3FFF) as usize;
                let mut data = Self::input(k, c, size);
                match self.ioctl(k, dev, request, &mut data) {
                    Ok(err) => {
                        if request >> 30 & 2 != 0 {
                            Self::output(k, c, &data);
                        }
                        c.resp.push_u32(err);
                    }
                    Err(what) => return Outcome::Unimplemented(what),
                }
            }
            // Close(u32 fd) -> u32 error
            2 => {
                let err = if self.fds.remove(&c.req.u32_at(0)).is_some() {
                    NV_SUCCESS
                } else {
                    NV_BAD_PARAMETER
                };
                c.resp.push_u32(err);
            }
            // Initialize(u32 tmem_size, handles processo + transfer memory) -> nada
            3 => {}
            // QueryEvent(u32 fd, u32 event_id) -> (handle, u32 error)
            4 => {
                let (_, r) = k.create_event();
                c.resp.copy_handles.push(r);
                c.resp.push_u32(NV_SUCCESS);
            }
            // SetClientPID(u64 aruid) / SetGraphicsFirmwareMemoryMarginEnabled
            8 | 13 => {}
            _ => return c.unimplemented(self.name),
        }
        Outcome::Reply
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ioctl_request_fields() {
        // _NV_IOWR(0x01, 0x04, struct de 32 bytes) da libnx
        let req: u32 = (3 << 30) | (32 << 16) | (0x01 << 8) | 0x04;
        assert_eq!((req >> 16) & 0x3FFF, 32);
        assert_eq!((req >> 8) & 0xFF, 1);
        assert_eq!(req & 0xFF, 4);
        assert_eq!(req >> 30, 3);
    }
}
