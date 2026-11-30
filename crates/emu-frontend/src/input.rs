//! Navegação por controle (Xbox One e outros via `gilrs`) e teclado.
//!
//! A interface só conhece [`Nav`]. Esta camada converte botões, analógico e
//! teclas nessas ações e cuida da repetição ao segurar uma direção.

use std::time::Duration;

/// Ações de navegação da interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Nav {
    Up,
    Down,
    Left,
    Right,
    /// A no Xbox / Enter.
    Confirm,
    /// B no Xbox / Esc.
    Back,
    /// LB / Q: aba anterior.
    PrevTab,
    /// RB / E: próxima aba.
    NextTab,
    /// X / Delete: ação secundária (remover fonte ou pasta).
    Secondary,
    /// Y / F5: recarregar biblioteca.
    Refresh,
    /// View (Back) / F11: tela cheia.
    ToggleFullscreen,
}

/// Mapeamento de botões. Os nomes do `gilrs` seguem a posição física: no
/// controle do Xbox One, South = A, East = B, West = X, North = Y.
pub fn map_button(b: gilrs::Button) -> Option<Nav> {
    use gilrs::Button::*;
    Some(match b {
        DPadUp => Nav::Up,
        DPadDown => Nav::Down,
        DPadLeft => Nav::Left,
        DPadRight => Nav::Right,
        South => Nav::Confirm,
        East => Nav::Back,
        LeftTrigger => Nav::PrevTab,
        RightTrigger => Nav::NextTab,
        West => Nav::Secondary,
        North => Nav::Refresh,
        Select => Nav::ToggleFullscreen,
        _ => return None,
    })
}

/// Zona morta do analógico.
pub const DEADZONE: f32 = 0.5;
/// Espera antes de começar a repetir, e intervalo entre repetições.
pub const REPEAT_DELAY: Duration = Duration::from_millis(400);
pub const REPEAT_RATE: Duration = Duration::from_millis(120);

/// Converte o analógico esquerdo numa direção (eixo dominante, com zona morta).
/// `y` positivo é para cima, como o `gilrs` reporta.
pub fn stick_direction(x: f32, y: f32) -> Option<Nav> {
    if x.abs() < DEADZONE && y.abs() < DEADZONE {
        return None;
    }
    Some(if x.abs() > y.abs() {
        if x > 0.0 { Nav::Right } else { Nav::Left }
    } else if y > 0.0 {
        Nav::Up
    } else {
        Nav::Down
    })
}

/// Repetição ao segurar uma direção (analógico ou direcional).
#[derive(Debug, Default)]
pub struct Repeater {
    held: Option<(Nav, Duration)>,
    next_fire: Duration,
}

impl Repeater {
    /// Atualiza com a direção segurada agora e o tempo atual; devolve a ação a
    /// emitir neste quadro, se houver.
    pub fn update(&mut self, dir: Option<Nav>, now: Duration) -> Option<Nav> {
        match (dir, self.held) {
            (None, _) => {
                self.held = None;
                None
            }
            (Some(d), Some((h, _))) if d == h => {
                if now >= self.next_fire {
                    self.next_fire = now + REPEAT_RATE;
                    Some(d)
                } else {
                    None
                }
            }
            (Some(d), _) => {
                self.held = Some((d, now));
                self.next_fire = now + REPEAT_DELAY;
                Some(d)
            }
        }
    }
}

/// Move a seleção numa grade com `cols` colunas e `len` itens.
/// Esquerda/direita andam na ordem (quebrando linha); cima/baixo pulam uma linha.
pub fn move_in_grid(sel: usize, len: usize, cols: usize, nav: Nav) -> usize {
    if len == 0 {
        return 0;
    }
    let cols = cols.max(1);
    let sel = sel.min(len - 1);
    match nav {
        Nav::Left => sel.saturating_sub(1),
        Nav::Right => (sel + 1).min(len - 1),
        Nav::Up => sel.checked_sub(cols).unwrap_or(sel),
        Nav::Down => {
            if sel + cols < len {
                sel + cols
            } else if sel / cols < (len - 1) / cols {
                len - 1 // última linha incompleta: vai para o último item
            } else {
                sel
            }
        }
        _ => sel,
    }
}

/// Move a seleção numa lista vertical.
pub fn move_in_list(sel: usize, len: usize, nav: Nav) -> usize {
    move_in_grid(sel, len, 1, nav)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xbox_buttons() {
        assert_eq!(map_button(gilrs::Button::South), Some(Nav::Confirm)); // A
        assert_eq!(map_button(gilrs::Button::East), Some(Nav::Back)); // B
        assert_eq!(map_button(gilrs::Button::LeftTrigger), Some(Nav::PrevTab)); // LB
        assert_eq!(map_button(gilrs::Button::RightTrigger), Some(Nav::NextTab)); // RB
        assert_eq!(map_button(gilrs::Button::DPadDown), Some(Nav::Down));
        assert_eq!(map_button(gilrs::Button::West), Some(Nav::Secondary)); // X
        assert_eq!(map_button(gilrs::Button::LeftTrigger2), None); // LT sem uso
    }

    #[test]
    fn stick_deadzone_and_dominant_axis() {
        assert_eq!(stick_direction(0.2, -0.3), None);
        assert_eq!(stick_direction(0.9, 0.6), Some(Nav::Right));
        assert_eq!(stick_direction(-0.6, 0.9), Some(Nav::Up));
        assert_eq!(stick_direction(0.1, -0.8), Some(Nav::Down));
        assert_eq!(stick_direction(-0.7, 0.0), Some(Nav::Left));
    }

    #[test]
    fn repeat_timing() {
        let ms = Duration::from_millis;
        let mut r = Repeater::default();
        assert_eq!(r.update(Some(Nav::Down), ms(0)), Some(Nav::Down)); // imediato
        assert_eq!(r.update(Some(Nav::Down), ms(100)), None); // ainda no atraso
        assert_eq!(r.update(Some(Nav::Down), ms(400)), Some(Nav::Down)); // começa a repetir
        assert_eq!(r.update(Some(Nav::Down), ms(450)), None);
        assert_eq!(r.update(Some(Nav::Down), ms(520)), Some(Nav::Down));
        assert_eq!(r.update(Some(Nav::Left), ms(530)), Some(Nav::Left)); // mudou: imediato
        assert_eq!(r.update(None, ms(540)), None);
        assert_eq!(r.update(Some(Nav::Left), ms(550)), Some(Nav::Left)); // soltou e apertou
    }

    #[test]
    fn grid_navigation() {
        // 7 itens em 3 colunas:
        // 0 1 2
        // 3 4 5
        // 6
        assert_eq!(move_in_grid(0, 7, 3, Nav::Left), 0);
        assert_eq!(move_in_grid(2, 7, 3, Nav::Right), 3);
        assert_eq!(move_in_grid(6, 7, 3, Nav::Right), 6);
        assert_eq!(move_in_grid(1, 7, 3, Nav::Down), 4);
        assert_eq!(move_in_grid(5, 7, 3, Nav::Down), 6); // linha incompleta
        assert_eq!(move_in_grid(6, 7, 3, Nav::Down), 6);
        assert_eq!(move_in_grid(4, 7, 3, Nav::Up), 1);
        assert_eq!(move_in_grid(1, 7, 3, Nav::Up), 1);
        assert_eq!(move_in_grid(10, 7, 3, Nav::Confirm), 6); // seleção fora do limite
        assert_eq!(move_in_grid(0, 0, 3, Nav::Down), 0);
        assert_eq!(move_in_list(2, 3, Nav::Down), 2);
    }
}
