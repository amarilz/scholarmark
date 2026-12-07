pub(crate) struct Progress {
    total: usize,
    current: usize,
}

impl Progress {
    pub(crate) fn new(total: usize) -> Self {
        Self { total, current: 0 }
    }

    pub(crate) fn stage(&mut self, message: &str) {
        self.current += 1;
        eprintln!("[{}/{}] {message}", self.current, self.total);
    }
}
