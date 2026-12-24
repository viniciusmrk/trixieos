#[derive(Clone, Copy)]
pub struct Url {
    pub host: [u8; 128],
    pub host_len: usize,
    pub port: u16,
    pub path: [u8; 512],
    pub path_len: usize,
    pub https: bool,
}
impl Url {
    pub const fn new() -> Self {
        Self { host:[0;128], host_len:0, port:80, path:[0;512], path_len:0, https:false }
    }
    pub fn host_str(&self)->&[u8]{ &self.host[..self.host_len] }
    pub fn path_str(&self)->&[u8]{ &self.path[..self.path_len] }
}
