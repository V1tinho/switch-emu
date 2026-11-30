//! Serviços HLE do Horizon (respondem a IPC no lugar dos processos do sistema).
//!
//! Cada serviço implementa [`Service`]: recebe a requisição já decodificada
//! e preenche a resposta. Comandos desconhecidos param a emulação com uma
//! mensagem clara (em vez de responder "ok" e esconder o problema).

pub mod fs;
pub mod set;
pub mod sm;
pub mod time;

use crate::Process;
use crate::ipc::{Request, Response};

/// Resultado de um comando de serviço.
pub enum Outcome {
    /// Resposta pronta (o `result` dela pode ser um erro do Horizon).
    Reply,
    /// O comando ainda não existe no emulador: a execução para.
    Unimplemented(String),
}

/// Contexto de uma chamada: requisição, resposta e objetos novos que o
/// serviço quer devolver (viram ids de domínio ou novas sessões).
pub struct Call<'a> {
    pub req: &'a Request,
    pub resp: Response,
    pub new_objects: Vec<Box<dyn Service>>,
}

impl Call<'_> {
    pub fn result(&mut self, code: u32) -> Outcome {
        self.resp.result = code;
        Outcome::Reply
    }

    pub fn unimplemented(&self, service: &str) -> Outcome {
        Outcome::Unimplemented(format!(
            "comando {} do serviço \"{service}\" ainda não implementado",
            self.req.command_id
        ))
    }
}

pub trait Service {
    fn name(&self) -> &str;
    fn call(&mut self, k: &mut Process, c: &mut Call) -> Outcome;
}

/// Monta um código de resultado do Horizon: `módulo | descrição << 9`.
pub const fn make_result(module: u32, description: u32) -> u32 {
    module | (description << 9)
}

/// Serviço registrado com esse nome no `sm:`, se o emulador já o implementa.
pub fn create(name: &str) -> Option<Box<dyn Service>> {
    Some(match name {
        "set" => Box::new(set::Settings),
        "fsp-srv" => Box::new(fs::FileSystemProxy),
        "time:u" => Box::new(time::StaticService::new("time:u")),
        "time:a" => Box::new(time::StaticService::new("time:a")),
        "time:s" => Box::new(time::StaticService::new("time:s")),
        _ => return None,
    })
}

/// Converte o `SmServiceName` (u64 com até 8 caracteres) em texto.
pub fn service_name(raw: u64) -> String {
    raw.to_le_bytes()
        .iter()
        .take_while(|&&b| b != 0)
        .map(|&b| b as char)
        .collect()
}
