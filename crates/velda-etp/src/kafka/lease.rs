use crate::arena::define_arena_lease;
use crate::connect::EtpStream;
use crate::kafka::pool::KafkaEtp;

define_arena_lease!(KafkaLease, KafkaEtp, EtpStream, connect_fresh, |s| s
    .pool
    .config
    .id);
