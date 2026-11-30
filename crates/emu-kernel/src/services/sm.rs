//! `sm:` — gerenciador de serviços. Comandos conforme o cliente da libnx
//! (`services/sm.c`) e a tabela do Eden (`hle/service/sm/sm.cpp`).

use super::{Call, Outcome, Service, make_result, service_name};
use crate::Process;

const MODULE_SM: u32 = 21;
pub const RESULT_INVALID_CLIENT: u32 = make_result(MODULE_SM, 2);
pub const RESULT_INVALID_SERVICE_NAME: u32 = make_result(MODULE_SM, 6);

#[derive(Default)]
pub struct Sm {
    initialized: bool,
}

impl Service for Sm {
    fn name(&self) -> &str {
        "sm:"
    }

    fn call(&mut self, k: &mut Process, c: &mut Call) -> Outcome {
        match c.req.command_id {
            // Initialize / RegisterClient (com PID)
            0 => {
                self.initialized = true;
                c.result(0)
            }
            // GetServiceHandle(name) -> move handle
            1 => {
                if !self.initialized {
                    return c.result(RESULT_INVALID_CLIENT);
                }
                let raw = c.req.u64_at(0);
                let name = service_name(raw);
                if name.is_empty() {
                    return c.result(RESULT_INVALID_SERVICE_NAME);
                }
                match super::create(&name) {
                    Some(svc) => {
                        k.log.push(format!("sm: GetServiceHandle(\"{name}\")"));
                        let h = k.new_session(svc);
                        c.resp.move_handles.push(h);
                        c.result(0)
                    }
                    None => Outcome::Unimplemented(format!(
                        "o programa pediu o serviço \"{name}\", que ainda não existe no emulador"
                    )),
                }
            }
            _ => c.unimplemented("sm:"),
        }
    }
}
