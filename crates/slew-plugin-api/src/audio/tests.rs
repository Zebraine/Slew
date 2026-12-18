use super::*;

#[test]
fn request_and_event_frames_have_fixed_little_endian_layout() {
    let mut bytes = Vec::new();
    write_request(&mut bytes, 256, &[7, 8]).unwrap();
    assert_eq!(bytes, b"LSA1\0\x01\0\0\0\0\0\0\x07\x08");
    assert_eq!(read_request(&bytes).unwrap(), (256, &[7, 8][..]));
    bytes.resize(13 + MAX_STATE, 0);
    assert!(read_request(&bytes).is_err());
    assert!(write_request(&mut bytes, 0, &vec![0; MAX_STATE + 1]).is_err());

    let output = Output::Events {
        latest_seq: 10,
        commands: vec![
            Command {
                seq: 8,
                kind: CommandKind::Play {
                    freq_hz: 880,
                    duration_ms: 120,
                    waveform: Waveform::Sine,
                },
            },
            Command {
                seq: 10,
                kind: CommandKind::Stop,
            },
        ],
    };
    write_output(&mut bytes, &output).unwrap();
    assert_eq!(bytes.len(), 56);
    assert_eq!(&bytes[32..40], &[1, 2, 112, 3, 120, 0, 0, 0]);
    assert_eq!(read_output(&bytes, 7).unwrap(), output);
    assert!(read_output(&bytes, 8).is_err());
    for (index, value) in [
        (0, 0),
        (4, 4),
        (8, 12),
        (16, 3),
        (20, 1),
        (24, 10),
        (32, 2),
        (33, 4),
        (35, 100),
        (36, 0),
        (38, 1),
        (49, 1),
        (50, 1),
        (52, 1),
        (55, 1),
    ] {
        let mut bad = bytes.clone();
        bad[index] = value;
        assert!(read_output(&bad, 0).is_err(), "byte {index}");
    }
    assert!(read_output(&bytes[..55], 0).is_err());
    bytes.push(0);
    assert!(read_output(&bytes, 0).is_err());
}

#[test]
fn bounded_commands_and_errors_and_exact_reuse() {
    let mut bytes = vec![];
    for output in [Output::None, Output::Unchanged(3)] {
        write_output(&mut bytes, &output).unwrap();
        assert_eq!(read_output(&bytes, 3).unwrap(), output);
        bytes[16] = 1;
        assert!(read_output(&bytes, 3).is_err());
    }
    write_output(&mut bytes, &Output::Unchanged(3)).unwrap();
    assert!(read_output(&bytes, 2).is_err());

    for count in [0, MAX_COMMANDS, MAX_COMMANDS + 1] {
        let output = Output::Events {
            latest_seq: count as u64,
            commands: (1..=count as u64)
                .map(|seq| Command {
                    seq,
                    kind: CommandKind::Play {
                        freq_hz: 0,
                        duration_ms: 10_000,
                        waveform: Waveform::Noise,
                    },
                })
                .collect(),
        };
        let result = write_output(&mut bytes, &output);
        if count == MAX_COMMANDS {
            result.unwrap();
            assert_eq!(bytes.len(), MAX_RESPONSE);
            assert_eq!(read_output(&bytes, 0).unwrap(), output);
        } else {
            assert!(result.is_err());
        }
    }
    let text = "€".repeat(683);
    write_error(&mut bytes, &text);
    assert_eq!(read_output(&bytes, 0).unwrap_err(), "€".repeat(682));
    bytes.push(255);
    assert_eq!(read_output(&bytes, 0).unwrap_err(), INVALID);
    bytes.resize(MAX_ERROR_RESPONSE + 1, 0);
    assert_eq!(read_output(&bytes, 0).unwrap_err(), INVALID);
}
