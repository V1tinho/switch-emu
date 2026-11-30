//! Mensagens IPC do Horizon: camada HIPC (cabeçalho, handles, descritores de
//! buffer) e camada CMIF (cabeçalho "SFCI"/"SFCO", domínios).
//!
//! Layout conforme os headers públicos da libnx (`sf/hipc.h`, `sf/cmif.h`).
//! A mensagem fica nos primeiros 0x100 bytes do TLS da thread que chama
//! `svcSendSyncRequest`; a resposta é escrita no mesmo lugar.

use thiserror::Error;

pub const MESSAGE_SIZE: usize = 0x100;
pub const CMIF_IN_MAGIC: u32 = 0x4943_4653; // "SFCI"
pub const CMIF_OUT_MAGIC: u32 = 0x4F43_4653; // "SFCO"
/// Bit que marca "há outras threads esperando" no valor de um mutex.
pub const HANDLE_WAIT_MASK: u32 = 0x4000_0000;

/// Tipo do comando (campo `type` do cabeçalho HIPC).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandType {
    Close,
    Request,
    Control,
    Other(u16),
}

impl CommandType {
    fn from_raw(t: u16) -> Self {
        match t {
            2 => Self::Close,
            4 | 6 => Self::Request,
            5 | 7 => Self::Control,
            o => Self::Other(o),
        }
    }
}

/// Descritor de buffer tipo A (entrada), B (saída) ou W (troca).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BufferDesc {
    pub address: u64,
    pub size: u64,
}

/// Descritor estático tipo X (ponteiro de entrada).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StaticDesc {
    pub index: u8,
    pub address: u64,
    pub size: u64,
}

/// Entrada da lista de recepção (tipo C: ponteiro de saída).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RecvListEntry {
    pub address: u64,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Request {
    pub raw_type: u16,
    pub pid: Option<u64>,
    pub copy_handles: Vec<u32>,
    pub move_handles: Vec<u32>,
    pub send_statics: Vec<StaticDesc>,
    pub send_buffers: Vec<BufferDesc>,
    pub recv_buffers: Vec<BufferDesc>,
    pub exch_buffers: Vec<BufferDesc>,
    pub recv_list: Vec<RecvListEntry>,
    /// Domínio: tipo (1 = mensagem, 2 = fechar), id do objeto e ids de entrada.
    pub domain: Option<DomainHeader>,
    pub command_id: u32,
    /// Bytes depois do cabeçalho CMIF (argumentos do comando).
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DomainHeader {
    pub kind: u8,
    pub object_id: u32,
    pub in_objects: Vec<u32>,
}

impl Request {
    pub fn command_type(&self) -> CommandType {
        CommandType::from_raw(self.raw_type)
    }

    /// Lê um valor dos argumentos (little-endian) no offset dado.
    pub fn u32_at(&self, off: usize) -> u32 {
        let mut b = [0u8; 4];
        let end = (off + 4).min(self.data.len());
        if off < end {
            b[..end - off].copy_from_slice(&self.data[off..end]);
        }
        u32::from_le_bytes(b)
    }

    pub fn u64_at(&self, off: usize) -> u64 {
        self.u32_at(off) as u64 | (self.u32_at(off + 4) as u64) << 32
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum IpcError {
    #[error("mensagem IPC truncada")]
    Truncated,
    #[error("cabeçalho CMIF inválido (magic {0:#x})")]
    BadMagic(u32),
}

fn word(msg: &[u8], i: usize) -> Result<u32, IpcError> {
    msg.get(i * 4..i * 4 + 4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        .ok_or(IpcError::Truncated)
}

/// Faz o parse de uma requisição. `is_domain` diz se a sessão está em modo
/// domínio (aí requisições comuns trazem um `CmifDomainInHeader`).
pub fn parse_request(msg: &[u8], is_domain: bool) -> Result<Request, IpcError> {
    let h0 = word(msg, 0)?;
    let h1 = word(msg, 1)?;
    let raw_type = (h0 & 0xFFFF) as u16;
    let n_statics = (h0 >> 16) & 0xF;
    let n_send = (h0 >> 20) & 0xF;
    let n_recv = (h0 >> 24) & 0xF;
    let n_exch = (h0 >> 28) & 0xF;
    let n_data = h1 & 0x3FF;
    let recv_static_mode = (h1 >> 10) & 0xF;
    let has_special = (h1 >> 31) != 0;

    let mut req = Request {
        raw_type,
        ..Default::default()
    };
    let mut w = 2usize;
    if has_special {
        let sp = word(msg, w)?;
        w += 1;
        if sp & 1 != 0 {
            req.pid = Some(word(msg, w)? as u64 | (word(msg, w + 1)? as u64) << 32);
            w += 2;
        }
        let (nc, nm) = ((sp >> 1) & 0xF, (sp >> 5) & 0xF);
        for _ in 0..nc {
            req.copy_handles.push(word(msg, w)?);
            w += 1;
        }
        for _ in 0..nm {
            req.move_handles.push(word(msg, w)?);
            w += 1;
        }
    }
    for _ in 0..n_statics {
        let a = word(msg, w)?;
        let addr_low = word(msg, w + 1)? as u64;
        w += 2;
        let address =
            addr_low | (((a >> 12) & 0xF) as u64) << 32 | (((a >> 6) & 0x3F) as u64) << 36;
        req.send_statics.push(StaticDesc {
            index: (a & 0x3F) as u8,
            address,
            size: (a >> 16) as u64,
        });
    }
    let buffers = |n: u32, out: &mut Vec<BufferDesc>, w: &mut usize| -> Result<(), IpcError> {
        for _ in 0..n {
            let size_low = word(msg, *w)? as u64;
            let addr_low = word(msg, *w + 1)? as u64;
            let c = word(msg, *w + 2)?;
            *w += 3;
            let address =
                addr_low | (((c >> 28) & 0xF) as u64) << 32 | (((c >> 2) & 0x3F_FFFF) as u64) << 36;
            let size = size_low | (((c >> 24) & 0xF) as u64) << 32;
            out.push(BufferDesc { address, size });
        }
        Ok(())
    };
    buffers(n_send, &mut req.send_buffers, &mut w)?;
    buffers(n_recv, &mut req.recv_buffers, &mut w)?;
    buffers(n_exch, &mut req.exch_buffers, &mut w)?;

    let data_start = w * 4;
    let data_end = data_start + n_data as usize * 4;
    if data_end > msg.len() {
        return Err(IpcError::Truncated);
    }
    // Lista de recepção logo depois das palavras de dados.
    let n_recv_list = match recv_static_mode {
        0 => 0,
        2 => 1, // "automático": uma entrada
        m => m - 2,
    };
    let mut rw = data_end / 4;
    for _ in 0..n_recv_list {
        let lo = word(msg, rw)? as u64;
        let hi = word(msg, rw + 1)?;
        rw += 2;
        req.recv_list.push(RecvListEntry {
            address: lo | ((hi & 0xFFFF) as u64) << 32,
            size: (hi >> 16) as u64,
        });
    }

    let cmd = req.command_type();
    if !matches!(cmd, CommandType::Request | CommandType::Control) {
        return Ok(req);
    }
    // Os dados CMIF começam alinhados a 16 bytes a partir do início da mensagem.
    let mut p = (data_start + 15) & !15;
    let mut payload_end = data_end;
    if is_domain && cmd == CommandType::Request {
        let d = msg.get(p..p + 16).ok_or(IpcError::Truncated)?;
        let n_objs = d[1] as usize;
        let data_size = u16::from_le_bytes([d[2], d[3]]) as usize;
        let object_id = u32::from_le_bytes(d[4..8].try_into().unwrap());
        p += 16;
        let objs_start = p + data_size;
        let mut in_objects = Vec::new();
        for i in 0..n_objs {
            in_objects.push(word(msg, objs_start / 4 + i)?);
        }
        req.domain = Some(DomainHeader {
            kind: d[0],
            object_id,
            in_objects,
        });
        if d[0] == 2 {
            return Ok(req); // fechar objeto do domínio: sem cabeçalho CMIF
        }
        payload_end = objs_start;
    }
    let magic = word(msg, p / 4)?;
    if magic != CMIF_IN_MAGIC {
        return Err(IpcError::BadMagic(magic));
    }
    req.command_id = word(msg, p / 4 + 2)?;
    let args = p + 16;
    req.data = msg
        .get(args..payload_end.max(args))
        .ok_or(IpcError::Truncated)?
        .to_vec();
    Ok(req)
}

/// Resposta montada por um serviço.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Response {
    pub result: u32,
    pub data: Vec<u8>,
    pub copy_handles: Vec<u32>,
    pub move_handles: Vec<u32>,
    /// Domínio: ids dos objetos de saída.
    pub out_objects: Vec<u32>,
}

impl Response {
    pub fn push_u32(&mut self, v: u32) {
        self.data.extend_from_slice(&v.to_le_bytes());
    }
    pub fn push_u64(&mut self, v: u64) {
        // Valores de 8 bytes ficam alinhados a 8 nos argumentos CMIF.
        while !self.data.len().is_multiple_of(8) {
            self.data.push(0);
        }
        self.data.extend_from_slice(&v.to_le_bytes());
    }
    pub fn push_bytes(&mut self, b: &[u8]) {
        self.data.extend_from_slice(b);
    }
}

/// Serializa a resposta no formato que `cmifParseResponse` da libnx espera.
pub fn write_response(resp: &Response, is_domain: bool) -> Vec<u8> {
    let has_special = !resp.copy_handles.is_empty() || !resp.move_handles.is_empty();
    let mut words: Vec<u32> = vec![0, 0];
    if has_special {
        words.push(
            ((resp.copy_handles.len() as u32) << 1) | ((resp.move_handles.len() as u32) << 5),
        );
        words.extend(&resp.copy_handles);
        words.extend(&resp.move_handles);
    }
    let data_words_start = words.len() * 4;
    let aligned = (data_words_start + 15) & !15;
    let mut payload = Vec::new();
    if is_domain {
        payload.extend_from_slice(&(resp.out_objects.len() as u32).to_le_bytes());
        payload.extend_from_slice(&[0u8; 12]);
    }
    payload.extend_from_slice(&CMIF_OUT_MAGIC.to_le_bytes());
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.extend_from_slice(&resp.result.to_le_bytes());
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.extend_from_slice(&resp.data);
    if is_domain {
        for o in &resp.out_objects {
            payload.extend_from_slice(&o.to_le_bytes());
        }
    }
    // Como a libnx faz nas requisições: reserva 16 bytes para o alinhamento.
    let n_data = (16 + payload.len()).div_ceil(4) as u32;
    words[0] = 0;
    words[1] = n_data | if has_special { 1 << 31 } else { 0 };
    let mut out: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    out.resize(aligned, 0);
    out.extend_from_slice(&payload);
    out.resize((data_words_start + n_data as usize * 4).max(out.len()), 0);
    out
}

/// Monta uma requisição (como a libnx faria). Usado nos testes.
#[cfg(test)]
pub fn build_request(
    cmd: u32,
    args: &[u8],
    pid: bool,
    copy_handles: &[u32],
    domain_object: Option<u32>,
    raw_type: u16,
) -> Vec<u8> {
    let has_special = pid || !copy_handles.is_empty();
    let mut size = 16usize;
    if domain_object.is_some() {
        size += 16;
    }
    size += 16 + args.len();
    let n_data = size.div_ceil(4) as u32;
    let mut words: Vec<u32> = vec![
        raw_type as u32,
        n_data | if has_special { 1 << 31 } else { 0 },
    ];
    if has_special {
        words.push(pid as u32 | (copy_handles.len() as u32) << 1);
        if pid {
            words.extend([0, 0]);
        }
        words.extend(copy_handles);
    }
    let dstart = words.len() * 4;
    let mut out: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    out.resize((dstart + 15) & !15, 0);
    if let Some(obj) = domain_object {
        out.extend_from_slice(&[1, 0]);
        out.extend_from_slice(&((16 + args.len()) as u16).to_le_bytes());
        out.extend_from_slice(&obj.to_le_bytes());
        out.extend_from_slice(&[0; 8]);
    }
    out.extend_from_slice(&CMIF_IN_MAGIC.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&cmd.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(args);
    out.resize(MESSAGE_SIZE, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_request_with_pid_and_args() {
        let msg = build_request(1, b"sm:\0\0\0\0\0", true, &[], None, 4);
        let r = parse_request(&msg, false).unwrap();
        assert_eq!(r.command_type(), CommandType::Request);
        assert_eq!(r.pid, Some(0));
        assert_eq!(r.command_id, 1);
        assert_eq!(&r.data[..8], b"sm:\0\0\0\0\0");
        assert_eq!(r.u64_at(0), u64::from_le_bytes(*b"sm:\0\0\0\0\0"));
    }

    #[test]
    fn parses_domain_request_and_copy_handles() {
        let msg = build_request(7, &[1, 2, 3, 4], false, &[0x55], Some(3), 6);
        let r = parse_request(&msg, true).unwrap();
        assert_eq!(r.copy_handles, vec![0x55]);
        assert_eq!(r.domain.as_ref().unwrap().object_id, 3);
        assert_eq!(r.command_id, 7);
        assert_eq!(r.u32_at(0), 0x0403_0201);
    }

    #[test]
    fn rejects_bad_magic() {
        let mut msg = build_request(0, &[], false, &[], None, 4);
        msg[16] = 0;
        assert!(matches!(
            parse_request(&msg, false),
            Err(IpcError::BadMagic(_))
        ));
    }

    #[test]
    fn buffer_descriptor_address_bits() {
        // Um descritor A com endereço de 39 bits e tamanho > 4 GiB.
        let address: u64 = 0x7A_1234_5678;
        let size: u64 = 0x3_0000_0010;
        let c = ((address >> 32) as u32 & 0xF) << 28
            | ((address >> 36) as u32 & 0x3F_FFFF) << 2
            | ((size >> 32) as u32 & 0xF) << 24;
        let words = [
            4u32 | 1 << 20,
            4,
            size as u32,
            address as u32,
            c,
            0,
            CMIF_IN_MAGIC,
            0,
            9,
            0,
        ];
        let mut msg: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        msg.resize(MESSAGE_SIZE, 0);
        // dados começam em 0x14 → alinhado em 0x20; ajusta a posição do cabeçalho
        let mut fixed = msg[..0x14].to_vec();
        fixed.resize(0x20, 0);
        fixed.extend_from_slice(&CMIF_IN_MAGIC.to_le_bytes());
        fixed.extend_from_slice(&[0; 4]);
        fixed.extend_from_slice(&9u32.to_le_bytes());
        fixed.resize(MESSAGE_SIZE, 0);
        let r = parse_request(&fixed, false).unwrap();
        assert_eq!(r.send_buffers, vec![BufferDesc { address, size }]);
        assert_eq!(r.command_id, 9);
    }

    #[test]
    fn response_layout_matches_libnx_parser() {
        let mut resp = Response::default();
        resp.push_u32(0xAABB_CCDD);
        resp.move_handles.push(0x1234);
        let out = write_response(&resp, false);
        let h1 = u32::from_le_bytes(out[4..8].try_into().unwrap());
        assert_eq!(h1 >> 31, 1, "special header");
        let sp = u32::from_le_bytes(out[8..12].try_into().unwrap());
        assert_eq!((sp >> 5) & 0xF, 1, "um move handle");
        assert_eq!(u32::from_le_bytes(out[12..16].try_into().unwrap()), 0x1234);
        // Dados alinhados a 16: SFCO em 0x10.
        assert_eq!(
            u32::from_le_bytes(out[16..20].try_into().unwrap()),
            CMIF_OUT_MAGIC
        );
        assert_eq!(
            u32::from_le_bytes(out[24..28].try_into().unwrap()),
            0,
            "result"
        );
        assert_eq!(
            u32::from_le_bytes(out[32..36].try_into().unwrap()),
            0xAABB_CCDD
        );
        // Domínio: cabeçalho extra com a contagem de objetos.
        let mut d = Response::default();
        d.out_objects.push(5);
        let out = write_response(&d, true);
        assert_eq!(u32::from_le_bytes(out[16..20].try_into().unwrap()), 1);
        assert_eq!(
            u32::from_le_bytes(out[32..36].try_into().unwrap()),
            CMIF_OUT_MAGIC
        );
        assert_eq!(u32::from_le_bytes(out[48..52].try_into().unwrap()), 5);
    }
}
