//! Estado compartilhado da GPU (objetos `nvmap`) e da tela (filas de buffers
//! do "nvnflinger" e o último quadro apresentado).
//!
//! Modelo simplificado do Eden (GPL-3.0-or-later), `src/core/hle/service/
//! nvnflinger/buffer_queue_*.cpp` e `nvdrv/devices/nvmap.cpp`: cada camada tem
//! uma fila com slots pré-alocados pelo programa (SET_PREALLOCATED_BUFFER).
//! Um buffer entregue (QUEUE_BUFFER) é apresentado na hora e o slot volta a
//! ficar livre; por isso o evento "há buffer livre" fica sempre sinalizado.

use std::collections::{BTreeMap, HashMap};

use emu_gpu::PixelFormat;

/// Um objeto `nvmap`: memória do processo registrada para a GPU.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NvMapObject {
    pub size: u32,
    pub id: u32,
    /// Endereço na memória do processo (definido por NVMAP_IOC_ALLOC).
    pub addr: u64,
    pub align: u32,
    pub kind: u8,
}

#[derive(Debug, Default)]
pub struct Gpu {
    /// handle → objeto
    pub nvmap: BTreeMap<u32, NvMapObject>,
    next_nvmap: u32,
}

impl Gpu {
    pub fn nvmap_create(&mut self, size: u32) -> u32 {
        self.next_nvmap += 1;
        let h = self.next_nvmap;
        self.nvmap.insert(
            h,
            NvMapObject {
                size,
                id: h,
                ..Default::default()
            },
        );
        h
    }

    pub fn nvmap_by_id(&self, id: u32) -> Option<(u32, &NvMapObject)> {
        self.nvmap
            .iter()
            .find(|(_, o)| o.id == id)
            .map(|(h, o)| (*h, o))
    }
}

/// Buffer descrito pelo programa (NvGraphicBuffer serializado).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphicBuffer {
    pub nvmap_id: u32,
    pub width: u32,
    pub height: u32,
    pub format: u32,
    /// NvLayout: 1 pitch, 2 tiled, 3 block-linear.
    pub layout: u32,
    pub pitch: u32,
    pub offset: u32,
    pub block_height_log2: u32,
}

impl GraphicBuffer {
    /// Lê o objeto serializado por `bqSetPreallocatedBuffer` da libnx:
    /// 10 palavras (magic "GBFR", largura, altura, stride, formato, uso, pid,
    /// refcount, numFds, numInts) seguidas dos inteiros do NvGraphicBuffer. O
    /// primeiro plano (NvSurface) começa no inteiro 13.
    pub fn parse(obj: &[u8]) -> Option<Self> {
        let u = |off: usize| {
            obj.get(off..off + 4)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        };
        if u(0)? != 0x4742_4652 {
            return None;
        }
        let ints = 40;
        let plane = ints + 13 * 4;
        Some(Self {
            nvmap_id: u(ints + 4)?,
            format: u(16)?,
            width: u(plane)?,
            height: u(plane + 4)?,
            layout: u(plane + 16)?,
            pitch: u(plane + 20)?,
            offset: u(plane + 28)?,
            block_height_log2: u(plane + 36)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotState {
    Free,
    Dequeued,
}

pub struct BufferQueue {
    pub slots: Vec<Option<GraphicBuffer>>,
    pub state: Vec<SlotState>,
    pub connected: bool,
    /// Evento "há buffer livre" (gravável, legível).
    pub buffer_event: (u32, u32),
    next_slot: usize,
}

pub const MAX_SLOTS: usize = 64;

impl BufferQueue {
    pub fn new(buffer_event: (u32, u32)) -> Self {
        Self {
            slots: vec![None; MAX_SLOTS],
            state: vec![SlotState::Free; MAX_SLOTS],
            connected: false,
            buffer_event,
            next_slot: 0,
        }
    }

    /// Próximo slot configurado e livre, em rodízio.
    pub fn dequeue(&mut self) -> Option<usize> {
        for k in 0..MAX_SLOTS {
            let i = (self.next_slot + k) % MAX_SLOTS;
            if self.slots[i].is_some() && self.state[i] == SlotState::Free {
                self.state[i] = SlotState::Dequeued;
                self.next_slot = i + 1;
                return Some(i);
            }
        }
        None
    }
}

/// Um quadro pronto para mostrar: RGBA8, `width * height * 4` bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Default)]
pub struct Display {
    /// binder id → fila
    pub queues: HashMap<u32, BufferQueue>,
    next_binder: u32,
    pub frames_presented: u64,
    pub last_frame: Option<Frame>,
    /// Evento de vsync (gravável, legível), criado sob demanda.
    pub vsync_event: Option<(u32, u32)>,
}

impl Display {
    pub fn add_queue(&mut self, buffer_event: (u32, u32)) -> u32 {
        self.next_binder += 1;
        self.queues
            .insert(self.next_binder, BufferQueue::new(buffer_event));
        self.next_binder
    }
}

/// Lê o buffer da memória do processo e converte para RGBA8.
pub fn compose(
    gpu: &Gpu,
    mem: &mut emu_mem::AddressSpace,
    gb: &GraphicBuffer,
) -> Result<Frame, String> {
    let fmt = PixelFormat::from_android(gb.format)
        .ok_or(format!("formato de pixel {} não suportado", gb.format))?;
    let (_, obj) = gpu
        .nvmap_by_id(gb.nvmap_id)
        .ok_or(format!("objeto nvmap {} não existe", gb.nvmap_id))?;
    if obj.addr == 0 {
        return Err(format!(
            "objeto nvmap {} sem memória (NVMAP_IOC_ALLOC)",
            gb.nvmap_id
        ));
    }
    let (pitch, h) = (gb.pitch as usize, gb.height as usize);
    let linear = match gb.layout {
        3 => {
            let size = emu_gpu::block_linear_size(pitch, h, gb.block_height_log2);
            let mut raw = vec![0u8; size];
            mem.read_privileged(obj.addr + gb.offset as u64, &mut raw)
                .map_err(|e| format!("lendo o framebuffer: {e}"))?;
            emu_gpu::deswizzle(&raw, pitch, h, gb.block_height_log2)
        }
        1 => {
            let mut raw = vec![0u8; pitch * h];
            mem.read_privileged(obj.addr + gb.offset as u64, &mut raw)
                .map_err(|e| format!("lendo o framebuffer: {e}"))?;
            raw
        }
        l => return Err(format!("layout de superfície {l} não suportado")),
    };
    Ok(Frame {
        width: gb.width,
        height: gb.height,
        rgba: emu_gpu::to_rgba8(&linear, pitch, gb.width as usize, h, fmt),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_graphic_buffer_like_libnx_writes_it() {
        let mut obj = vec![0u8; 40 + 0x51 * 4];
        let put =
            |o: &mut Vec<u8>, off: usize, v: u32| o[off..off + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut obj, 0, 0x4742_4652);
        put(&mut obj, 16, 1); // RGBA8888
        put(&mut obj, 44, 7); // nvmap_id (inteiro 1)
        let plane = 40 + 52;
        put(&mut obj, plane, 1280);
        put(&mut obj, plane + 4, 720);
        put(&mut obj, plane + 16, 3);
        put(&mut obj, plane + 20, 5120);
        put(&mut obj, plane + 28, 0x3C_0000);
        put(&mut obj, plane + 36, 4);
        let gb = GraphicBuffer::parse(&obj).unwrap();
        assert_eq!(
            gb,
            GraphicBuffer {
                nvmap_id: 7,
                width: 1280,
                height: 720,
                format: 1,
                layout: 3,
                pitch: 5120,
                offset: 0x3C_0000,
                block_height_log2: 4
            }
        );
        obj[0] = 0;
        assert_eq!(GraphicBuffer::parse(&obj), None);
    }

    #[test]
    fn dequeue_round_robin_over_configured_slots() {
        let mut q = BufferQueue::new((1, 2));
        assert_eq!(q.dequeue(), None, "sem buffers configurados");
        let gb = GraphicBuffer {
            nvmap_id: 1,
            width: 1,
            height: 1,
            format: 1,
            layout: 1,
            pitch: 64,
            offset: 0,
            block_height_log2: 0,
        };
        q.slots[0] = Some(gb);
        q.slots[1] = Some(gb);
        assert_eq!(q.dequeue(), Some(0));
        assert_eq!(q.dequeue(), Some(1));
        assert_eq!(q.dequeue(), None, "os dois estão com o programa");
        q.state[0] = SlotState::Free;
        assert_eq!(q.dequeue(), Some(0));
    }
}
