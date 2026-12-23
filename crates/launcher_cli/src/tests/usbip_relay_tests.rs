use super::*;

#[test]
fn bus_ids_are_digits_dash_digits() {
    for ok in ["2-3", "1-10", "12-4"] {
        assert!(valid_busid(ok), "{ok}");
    }
    for bad in ["", "2", "2-", "-3", "2-3-4", "2-3; rm -rf /", "a-b", "1234-1"] {
        assert!(!valid_busid(bad), "{bad}");
    }
}

#[test]
fn pump_copies_everything_and_counts_it() {
    let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
    let mut out = Vec::new();
    assert_eq!(pump(&data[..], &mut out).unwrap(), data.len() as u64);
    assert_eq!(out, data);
}

#[test]
fn pump_relays_a_tcp_connection_both_ways() {
    // the relay's shape: a loopback connection whose far side echoes
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let echo = std::thread::spawn(move || {
        let (s, _) = l.accept().unwrap();
        let w = s.try_clone().unwrap();
        pump(&s, &w).unwrap()
    });
    let c = std::net::TcpStream::connect(addr).unwrap();
    let mut w = c.try_clone().unwrap();
    w.write_all(b"OP_REQ_IMPORT").unwrap();
    w.shutdown(Shutdown::Write).unwrap();
    let mut got = Vec::new();
    pump(&c, &mut got).unwrap();
    assert_eq!(got, b"OP_REQ_IMPORT");
    assert_eq!(echo.join().unwrap(), 13);
}
