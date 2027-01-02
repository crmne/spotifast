//! The proxy type the shared engine configuration names. Android applies the
//! network's own proxy; there is no setting for one here.

#[derive(Clone, Debug, Default, PartialEq)]
pub enum ProxyConfig {
    #[default]
    Off,
}
