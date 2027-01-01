// Shared development-only protocol script: no real accounts or peers.
pub struct WireStep {
    pub command: &'static [u8],
    pub replies: &'static [&'static [u8]],
}

pub struct WireCase {
    pub name: &'static str,
    pub port: u16,
    pub greeting: &'static [u8],
    pub steps: &'static [WireStep],
}

pub const POP_INITIAL: WireCase = WireCase {
    name: "pop-initial",
    port: 110,
    greeting: b"+OK fixture ready\r\n",
    steps: &[
        WireStep {
            command: b"CAPA\r\n",
            replies: &[b"-ERR no cap\r\n"],
        },
        WireStep {
            command: b"USER fixture\r\n",
            replies: &[b"+OK user\r\n"],
        },
        WireStep {
            command: b"PASS fixture-pass\r\n",
            replies: &[b"+OK auth\r\n"],
        },
        WireStep {
            command: b"STAT\r\n",
            replies: &[b"+OK 2 64\r\n"],
        },
        WireStep {
            command: b"UIDL\r\n",
            replies: &[
                b"+OK listing\r\n",
                b"1 fixture-one\r\n",
                b"2 fixture-two\r\n",
                b".\r\n",
            ],
        },
        WireStep {
            command: b"LIST\r\n",
            replies: &[b"+OK sizes\r\n", b"1 32\r\n", b"2 32\r\n", b".\r\n"],
        },
        WireStep {
            command: b"TOP 1 0\r\n",
            replies: &[b"+OK top\r\n", b"Subject: first\r\n", b"\r\n", b".\r\n"],
        },
        WireStep {
            command: b"TOP 2 0\r\n",
            replies: &[b"-ERR TOP unsupported\r\n"],
        },
        WireStep {
            command: b"RETR 2\r\n",
            replies: &[
                b"+OK retrieved\r\n",
                b"Subject: second\r\n",
                b"\r\n",
                b"body\r\n",
                b".\r\n",
            ],
        },
        WireStep {
            command: b"QUIT\r\n",
            replies: &[b"+OK bye\r\n"],
        },
    ],
};

pub const POP_RECONNECT: WireCase = WireCase {
    name: "pop-reconnect",
    port: 110,
    greeting: b"+OK fixture ready\r\n",
    steps: &[
        WireStep {
            command: b"CAPA\r\n",
            replies: &[b"-ERR no cap\r\n"],
        },
        WireStep {
            command: b"USER fixture\r\n",
            replies: &[b"+OK user\r\n"],
        },
        WireStep {
            command: b"PASS fixture-pass\r\n",
            replies: &[b"+OK auth\r\n"],
        },
        WireStep {
            command: b"STAT\r\n",
            replies: &[b"+OK 2 64\r\n"],
        },
        WireStep {
            command: b"UIDL\r\n",
            replies: &[
                b"+OK listing\r\n",
                b"1 fixture-two\r\n",
                b"2 fixture-one\r\n",
                b".\r\n",
            ],
        },
        WireStep {
            command: b"LIST\r\n",
            replies: &[b"+OK sizes\r\n", b"1 32\r\n", b"2 32\r\n", b".\r\n"],
        },
        WireStep {
            command: b"DELE 2\r\n",
            replies: &[b"+OK marked\r\n"],
        },
        WireStep {
            command: b"QUIT\r\n",
            replies: &[b"+OK bye\r\n"],
        },
    ],
};

pub const SMTP_REFUSED: WireCase = WireCase {
    name: "smtp-refused",
    port: 25,
    greeting: b"220 fixture ready\r\n",
    steps: &[
        WireStep {
            command: b"EHLO i2pmail.invalid\r\n",
            replies: &[
                b"250-fixture\r\n",
                b"250-SIZE 10000\r\n",
                b"250 AUTH LOGIN\r\n",
            ],
        },
        WireStep {
            command: b"AUTH LOGIN\r\n",
            replies: &[b"334 user\r\n"],
        },
        WireStep {
            command: b"Zml4dHVyZQ==\r\n",
            replies: &[b"334 pass\r\n"],
        },
        WireStep {
            command: b"Zml4dHVyZS1wYXNz\r\n",
            replies: &[b"235 auth\r\n"],
        },
        WireStep {
            command: b"MAIL FROM:<sender@fixture.invalid>\r\n",
            replies: &[b"250 sender\r\n"],
        },
        WireStep {
            command: b"RCPT TO:<recipient@fixture.invalid>\r\n",
            replies: &[b"550 refused\r\n"],
        },
    ],
};

pub const CASES: &[&WireCase] = &[&POP_INITIAL, &POP_RECONNECT, &SMTP_REFUSED];
