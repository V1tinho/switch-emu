//! `vi:m` / `vi:s` / `vi:u` — serviços de tela, e o binder (IHOSBinderDriver)
//! que transporta o protocolo Android IGraphicBufferProducer em "parcels".
//!
//! Comandos conforme o cliente da libnx (`services/vi.c`, `display/binder.c`,
//! `display/parcel.c`, `display/buffer_producer.c`) e a tabela do Eden
//! (GPL-3.0-or-later): `src/core/hle/service/vi/application_display_service.cpp`,
//! `vi_types.h` (NativeWindow) e `nvnflinger/buffer_queue_producer.cpp`.

use super::{Call, Outcome, Service};
use crate::Process;
use crate::display::{GraphicBuffer, SlotState, compose};

pub const DISPLAY_WIDTH: u32 = 1280;
pub const DISPLAY_HEIGHT: u32 = 720;

/// IManagerRootService / ISystemRootService / IApplicationRootService:
/// só GetDisplayService (comando 2, 1 ou 0, conforme o tipo).
pub struct RootService {
    name: &'static str,
    command: u32,
}

impl RootService {
    pub fn new(name: &'static str) -> Self {
        let command = match name {
            "vi:m" => 2,
            "vi:s" => 1,
            _ => 0,
        };
        Self { name, command }
    }
}

impl Service for RootService {
    fn name(&self) -> &str {
        self.name
    }

    fn call(&mut self, _k: &mut Process, c: &mut Call) -> Outcome {
        if c.req.command_id == self.command {
            c.new_objects.push(Box::new(ApplicationDisplayService));
            Outcome::Reply
        } else {
            c.unimplemented(self.name)
        }
    }
}

struct ApplicationDisplayService;

/// Parcel serializado: cabeçalho {payload_size, payload_off, objects_size,
/// objects_off} + payload (como `parcelTransact` da libnx lê).
fn serialize_parcel(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 + payload.len());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(16 + payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

impl Service for ApplicationDisplayService {
    fn name(&self) -> &str {
        "IApplicationDisplayService"
    }

    fn call(&mut self, k: &mut Process, c: &mut Call) -> Outcome {
        match c.req.command_id {
            // GetRelayService / GetIndirectDisplayTransactionService -> IHOSBinderDriver
            100 | 103 => c.new_objects.push(Box::new(HosBinderDriver)),
            // GetSystemDisplayService / GetManagerDisplayService
            101 => c
                .new_objects
                .push(Box::new(Unused("ISystemDisplayService"))),
            102 => c.new_objects.push(Box::new(ManagerDisplayService)),
            // OpenDisplay(DisplayName 0x40) / OpenDefaultDisplay -> u64 display_id
            1010 | 1011 => {
                if c.req.command_id == 1010 {
                    let name: String = c
                        .req
                        .data
                        .iter()
                        .take(0x40)
                        .take_while(|&&b| b != 0)
                        .map(|&b| b as char)
                        .collect();
                    k.log.push(format!("vi: OpenDisplay(\"{name}\")"));
                }
                c.resp.push_u64(0);
            }
            // CloseDisplay(u64) / SetDisplayEnabled / SetLayerScalingMode / DestroyStrayLayer
            1020 | 1101 | 2101 | 2031 => {}
            // GetDisplayResolution(u64 id) -> (s64 width, s64 height)
            1102 => {
                c.resp.push_u64(DISPLAY_WIDTH as u64);
                c.resp.push_u64(DISPLAY_HEIGHT as u64);
            }
            // CreateStrayLayer(u32 flags, u64 display_id) -> (u64 layer_id, u64 size), buffer B com o parcel
            2030 => create_stray_layer(k, c),
            // GetDisplayVsyncEvent(u64) -> handle
            5202 => {
                let ev = match k.display.vsync_event {
                    Some(e) => e,
                    None => {
                        let e = k.create_event();
                        k.display.vsync_event = Some(e);
                        e
                    }
                };
                let h = k.duplicate_handle(ev.1).expect("evento existe");
                c.resp.copy_handles.push(h);
            }
            _ => return c.unimplemented("IApplicationDisplayService"),
        }
        Outcome::Reply
    }
}

/// CreateStrayLayer: cria a fila de buffers da camada e escreve o parcel da
/// NativeWindow no buffer B. Usado pelo IApplicationDisplayService (2030) e
/// pelo IManagerDisplayService (2012, firmware 7.0.0+ segundo a libnx).
fn create_stray_layer(k: &mut Process, c: &mut Call) {
    let event = k.create_event();
    k.signal_writable_event(event.0); // começa com buffers livres
    let binder = k.display.add_queue(event);
    // NativeWindow (vi_types.h do Eden): magic 2, pid 1, id, pad, "dispdrv", pad.
    let mut nw = Vec::with_capacity(0x28);
    nw.extend_from_slice(&2u32.to_le_bytes());
    nw.extend_from_slice(&1u32.to_le_bytes());
    nw.extend_from_slice(&(binder as u64).to_le_bytes());
    nw.extend_from_slice(&[0; 8]);
    nw.extend_from_slice(b"dispdrv\0");
    nw.extend_from_slice(&[0; 8]);
    let parcel = serialize_parcel(&nw);
    let out = c.req.recv_buffers.first().copied().unwrap_or_default();
    let n = parcel.len().min(out.size as usize);
    let _ = k.mem.write_privileged(out.address, &parcel[..n]);
    k.log
        .push(format!("vi: CreateStrayLayer → camada {binder}"));
    c.resp.push_u64(binder as u64);
    c.resp.push_u64(parcel.len() as u64);
}

/// IManagerDisplayService (tabela do Eden `manager_display_service.cpp`, mais o
/// 2012 que a libnx usa para camadas avulsas).
struct ManagerDisplayService;

impl Service for ManagerDisplayService {
    fn name(&self) -> &str {
        "IManagerDisplayService"
    }

    fn call(&mut self, k: &mut Process, c: &mut Call) -> Outcome {
        match c.req.command_id {
            // CreateStrayLayer
            2012 => create_stray_layer(k, c),
            // DestroyManagedLayer, AddToLayerStack, SetLayerVisibility
            2011 | 6000 | 6002 => {}
            _ => return c.unimplemented("IManagerDisplayService"),
        }
        Outcome::Reply
    }
}

/// Interfaces que a libnx abre na inicialização mas os testes não usam.
struct Unused(&'static str);

impl Service for Unused {
    fn name(&self) -> &str {
        self.0
    }
    fn call(&mut self, _k: &mut Process, c: &mut Call) -> Outcome {
        c.unimplemented(self.0)
    }
}

// ------------------------------------------------------------------ parcels

struct ParcelReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> ParcelReader<'a> {
    /// Recebe o parcel serializado (cabeçalho + payload).
    fn new(raw: &'a [u8]) -> Result<Self, String> {
        let u = |o: usize| {
            raw.get(o..o + 4)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
        };
        let (size, off) = (u(0).ok_or("parcel curto")?, u(4).ok_or("parcel curto")?);
        let data = raw
            .get(off..off + size)
            .ok_or("parcel com tamanho inválido")?;
        Ok(Self { data, pos: 0 })
    }

    fn read(&mut self, n: usize) -> Result<&'a [u8], String> {
        let s = self
            .data
            .get(self.pos..self.pos + n)
            .ok_or("parcel terminou antes do esperado")?;
        self.pos += n.div_ceil(4) * 4;
        Ok(s)
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_le_bytes(self.read(4)?.try_into().unwrap()))
    }

    /// Política (i32) + String16 (tamanho + caracteres UTF-16 com terminador).
    fn interface_token(&mut self) -> Result<String, String> {
        self.i32()?;
        let len = self.i32()? as usize;
        let raw = self.read((len + 1) * 2)?;
        let (units, _) = raw.as_chunks::<2>();
        Ok(units
            .iter()
            .take(len)
            .map(|&c| char::from_u32(u16::from_le_bytes(c) as u32).unwrap_or('?'))
            .collect())
    }

    /// Objeto "achatado": i32 tamanho, i32 número de fds, dados.
    fn flattened(&mut self) -> Result<&'a [u8], String> {
        let len = self.i32()? as usize;
        let fds = self.i32()?;
        if fds != 0 {
            return Err("parcel com descritores de arquivo".into());
        }
        self.read(len)
    }
}

#[derive(Default)]
struct ParcelWriter(Vec<u8>);

impl ParcelWriter {
    fn i32(&mut self, v: i32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn data(&mut self, d: &[u8]) -> &mut Self {
        self.0.extend_from_slice(d);
        while !self.0.len().is_multiple_of(4) {
            self.0.push(0);
        }
        self
    }
    fn flattened(&mut self, d: &[u8]) -> &mut Self {
        self.i32(d.len() as i32).i32(0).data(d)
    }
}

const INTERFACE: &str = "android.gui.IGraphicBufferProducer";

/// Códigos de transação (buffer_producer.c da libnx).
mod code {
    pub const REQUEST_BUFFER: u32 = 1;
    pub const DEQUEUE_BUFFER: u32 = 3;
    pub const QUEUE_BUFFER: u32 = 7;
    pub const CANCEL_BUFFER: u32 = 8;
    pub const QUERY: u32 = 9;
    pub const CONNECT: u32 = 10;
    pub const DISCONNECT: u32 = 11;
    pub const SET_PREALLOCATED_BUFFER: u32 = 14;
}

/// Status do Android: 0 ok; negativos são -errno.
const STATUS_WOULD_BLOCK: i32 = -11;
const STATUS_BAD_VALUE: i32 = -22;

/// BqBufferOutput: largura, altura, dica de transformação, buffers pendentes.
fn buffer_output() -> [u8; 16] {
    let mut o = [0u8; 16];
    o[0..4].copy_from_slice(&DISPLAY_WIDTH.to_le_bytes());
    o[4..8].copy_from_slice(&DISPLAY_HEIGHT.to_le_bytes());
    o
}

/// Executa uma transação na fila `binder`. Devolve o parcel de resposta (payload).
pub fn transact(k: &mut Process, binder: u32, code: u32, raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut p = ParcelReader::new(raw)?;
    let token = p.interface_token()?;
    if token != INTERFACE {
        return Err(format!("interface de binder inesperada: \"{token}\""));
    }
    let q = k
        .display
        .queues
        .get_mut(&binder)
        .ok_or(format!("binder {binder} não existe"))?;
    let mut out = ParcelWriter::default();
    match code {
        code::CONNECT => {
            let _listener = p.i32()?;
            let _api = p.i32()?;
            q.connected = true;
            out.data(&buffer_output()).i32(0);
        }
        code::SET_PREALLOCATED_BUFFER => {
            let slot = p.i32()? as usize;
            let has = p.i32()?;
            let status = if slot >= q.slots.len() {
                STATUS_BAD_VALUE
            } else if has != 0 {
                let gb = GraphicBuffer::parse(p.flattened()?).ok_or("NvGraphicBuffer inválido")?;
                q.slots[slot] = Some(gb);
                q.state[slot] = SlotState::Free;
                0
            } else {
                q.slots[slot] = None;
                0
            };
            out.i32(status);
        }
        code::DEQUEUE_BUFFER => {
            let is_async = p.i32()? != 0;
            match q.dequeue() {
                Some(slot) => {
                    // Sem trabalho pendente na GPU: fence vazio (num_fences = 0).
                    out.i32(slot as i32).i32(1).flattened(&[0u8; 0x24]).i32(0);
                }
                None => {
                    let st = if is_async {
                        STATUS_WOULD_BLOCK
                    } else {
                        STATUS_BAD_VALUE
                    };
                    out.i32(-1).i32(0).i32(st);
                }
            }
        }
        code::REQUEST_BUFFER => {
            let slot = p.i32()? as usize;
            let ok = q.slots.get(slot).is_some_and(|s| s.is_some());
            out.i32(0).i32(if ok { 0 } else { STATUS_BAD_VALUE });
        }
        code::QUEUE_BUFFER => {
            let slot = p.i32()? as usize;
            let _input = p.flattened()?;
            let gb = q
                .slots
                .get(slot)
                .copied()
                .flatten()
                .filter(|_| q.state[slot] == SlotState::Dequeued)
                .ok_or(format!(
                    "QUEUE_BUFFER de um slot que não foi retirado: {slot}"
                ))?;
            q.state[slot] = SlotState::Free;
            let event = q.buffer_event.0;
            let frame = compose(&k.gpu, &mut k.mem, &gb)?;
            k.display.frames_presented += 1;
            k.display.last_frame = Some(frame);
            k.signal_writable_event(event);
            if let Some((w, _)) = k.display.vsync_event {
                k.signal_writable_event(w);
            }
            out.data(&buffer_output()).i32(0);
        }
        code::CANCEL_BUFFER => {
            let slot = p.i32()? as usize;
            if let Some(s) = q.state.get_mut(slot) {
                *s = SlotState::Free;
            }
            out.i32(0);
        }
        code::QUERY => {
            let v = match p.i32()? {
                0 | 6 => DISPLAY_WIDTH as i32,  // Width / DefaultWidth
                1 | 7 => DISPLAY_HEIGHT as i32, // Height / DefaultHeight
                2 => 1,                         // Format: RGBA8888
                _ => 0,
            };
            out.i32(v).i32(0);
        }
        code::DISCONNECT => {
            q.connected = false;
            out.i32(0);
        }
        _ => {
            return Err(format!(
                "transação {code} do IGraphicBufferProducer ainda não implementada"
            ));
        }
    }
    Ok(out.0)
}

/// IHOSBinderDriver (relay).
struct HosBinderDriver;

impl HosBinderDriver {
    fn transact_cmd(k: &mut Process, c: &mut Call, auto: bool) -> Outcome {
        let (binder, code) = (c.req.u32_at(0), c.req.u32_at(4));
        // Entrada: buffer A (comando 0) ou ponteiro X / buffer A (comando 3, "auto").
        let src = if auto {
            c.req
                .send_statics
                .iter()
                .find(|s| s.size > 0)
                .map(|s| (s.address, s.size))
        } else {
            None
        }
        .or_else(|| c.req.send_buffers.first().map(|b| (b.address, b.size)))
        .unwrap_or_default();
        let mut raw = vec![0u8; (src.1 as usize).min(0x10000)];
        if k.mem.read_privileged(src.0, &mut raw).is_err() {
            return c.result(crate::result::INVALID_CURRENT_MEMORY as u32);
        }
        let payload = match transact(k, binder, code, &raw) {
            Ok(p) => p,
            Err(what) => return Outcome::Unimplemented(what),
        };
        let reply = serialize_parcel(&payload);
        let dst = if auto {
            c.req
                .recv_list
                .iter()
                .find(|r| r.size > 0 && r.address != 0)
                .map(|r| (r.address, r.size))
        } else {
            None
        }
        .or_else(|| c.req.recv_buffers.first().map(|b| (b.address, b.size)))
        .unwrap_or_default();
        let n = reply.len().min(dst.1 as usize);
        let _ = k.mem.write_privileged(dst.0, &reply[..n]);
        Outcome::Reply
    }
}

impl Service for HosBinderDriver {
    fn name(&self) -> &str {
        "IHOSBinderDriver"
    }

    fn call(&mut self, k: &mut Process, c: &mut Call) -> Outcome {
        match c.req.command_id {
            0 => Self::transact_cmd(k, c, false),
            3 => Self::transact_cmd(k, c, true),
            // AdjustRefcount(id, addval, type)
            1 => Outcome::Reply,
            // GetNativeHandle(id, u32) -> handle do evento "há buffer livre"
            2 => {
                let binder = c.req.u32_at(0);
                let Some(q) = k.display.queues.get(&binder) else {
                    return c.result(crate::result::INVALID_HANDLE as u32);
                };
                let r = q.buffer_event.1;
                let h = k.duplicate_handle(r).expect("evento existe");
                c.resp.copy_handles.push(h);
                Outcome::Reply
            }
            _ => c.unimplemented("IHOSBinderDriver"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(w: &mut ParcelWriter) {
        w.i32(0x100).i32(INTERFACE.len() as i32);
        let utf16: Vec<u8> = INTERFACE
            .encode_utf16()
            .chain([0])
            .flat_map(|c| c.to_le_bytes())
            .collect();
        w.data(&utf16);
    }

    #[test]
    fn parcel_roundtrip_like_libnx() {
        let mut w = ParcelWriter::default();
        token(&mut w);
        w.i32(7).flattened(&[1, 2, 3, 4, 5]);
        let raw = serialize_parcel(&w.0);
        let mut r = ParcelReader::new(&raw).unwrap();
        assert_eq!(r.interface_token().unwrap(), INTERFACE);
        assert_eq!(r.i32().unwrap(), 7);
        assert_eq!(r.flattened().unwrap(), &[1, 2, 3, 4, 5]);
        assert!(r.i32().is_err(), "acabou");
    }

    #[test]
    fn native_window_parcel_has_binder_id_in_word_2() {
        // A libnx lê payload[2] (u32) como id do binder.
        let mut nw = vec![0u8; 0x28];
        nw[8..12].copy_from_slice(&5u32.to_le_bytes());
        let p = serialize_parcel(&nw);
        let off = u32::from_le_bytes(p[4..8].try_into().unwrap()) as usize;
        assert_eq!(
            u32::from_le_bytes(p[off + 8..off + 12].try_into().unwrap()),
            5
        );
    }
}
