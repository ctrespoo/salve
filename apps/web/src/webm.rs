//! Troca o contêiner WebM por Ogg sem recodificar o Opus.
//!
//! Chrome e Edge só gravam Opus em WebM, e outros clientes Matrix esperam mensagens de voz em Ogg.

use ogg::{PacketWriteEndInfo, PacketWriter};

const SEGMENT: u32 = 0x1853_8067;
const CLUSTER: u32 = 0x1F43_B675;
const BLOCK_GROUP: u32 = 0xA0;
const TRACKS: u32 = 0x1654_AE6B;
const TRACK_ENTRY: u32 = 0xAE;
const CODEC_PRIVATE: u32 = 0x63A2;
const SIMPLE_BLOCK: u32 = 0xA3;
const BLOCK: u32 = 0xA1;
const SERIAL: u32 = 0x5341_4c56;

/// Inteiro de largura variável do EBML. Devolve o valor, o tamanho e se é "desconhecido".
fn vint(data: &[u8], keep_marker: bool) -> Option<(u64, usize, bool)> {
    let first = *data.first()?;
    let length = first.leading_zeros() as usize + 1;
    if length > 8 {
        return None;
    }
    let marker = 0x80u64 >> (length - 1);
    let mut value = if keep_marker { u64::from(first) } else { u64::from(first) & (marker - 1) };
    let mut unknown = !keep_marker && value == marker - 1;
    for &byte in data.get(1..length)? {
        value = value << 8 | u64::from(byte);
        unknown &= byte == 0xFF;
    }
    Some((value, length, unknown))
}

/// Amostras a 48 kHz de um pacote Opus, pelo byte TOC (RFC 6716, seção 3.1).
fn packet_samples(packet: &[u8]) -> Option<u64> {
    let toc = *packet.first()?;
    let config = toc >> 3;
    let frame = match config {
        0..=11 => [480, 960, 1920, 2880][usize::from(config % 4)],
        12..=15 => [480, 960][usize::from(config % 2)],
        _ => [120, 240, 480, 960][usize::from(config % 4)],
    };
    let frames = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => u64::from(packet.get(1)? & 0x3F),
    };
    Some(frame * frames)
}

/// Cabeçalho e pacotes Opus. Um arquivo cortado rende o que houver antes do corte.
fn demux(mut data: &[u8]) -> (Option<&[u8]>, Vec<&[u8]>) {
    let (mut head, mut packets) = (None, Vec::new());
    while let Some((id, id_length, _)) = vint(data, true) {
        let Some((size, size_length, unknown)) = data.get(id_length..).and_then(|d| vint(d, false)) else {
            break;
        };
        data = &data[id_length + size_length..];
        let id = u32::try_from(id).unwrap_or(0);
        // Nos elementos que só agrupam, basta seguir lendo os filhos; assim tamanhos
        // desconhecidos, comuns na gravação ao vivo, não atrapalham.
        if matches!(id, SEGMENT | CLUSTER | BLOCK_GROUP | TRACKS | TRACK_ENTRY) {
            continue;
        }
        let size = usize::try_from(size).unwrap_or(usize::MAX);
        if unknown || size > data.len() {
            break;
        }
        let (body, rest) = data.split_at(size);
        data = rest;
        match id {
            CODEC_PRIVATE if body.starts_with(b"OpusHead") => head = Some(body),
            SIMPLE_BLOCK | BLOCK => {
                // Número da faixa, 2 bytes de tempo e 1 de sinalizadores. O MediaRecorder não usa lacing.
                if let Some((_, track_length, _)) = vint(body, false)
                    && let Some(&flags) = body.get(track_length + 2)
                    && flags & 0x06 == 0
                {
                    packets.push(&body[track_length + 3..]);
                }
            }
            _ => {}
        }
    }
    (head, packets)
}

/// `None` quando o arquivo não é um WebM com Opus.
pub fn opus_to_ogg(webm: &[u8]) -> Option<Vec<u8>> {
    let (head, packets) = demux(webm);
    let head = head?;
    if packets.is_empty() {
        return None;
    }
    let mut writer = PacketWriter::new(Vec::new());
    writer.write_packet(head.to_vec(), SERIAL, PacketWriteEndInfo::EndPage, 0).ok()?;
    let mut tags = b"OpusTags".to_vec();
    tags.extend_from_slice(&5u32.to_le_bytes());
    tags.extend_from_slice(b"Salve");
    tags.extend_from_slice(&0u32.to_le_bytes());
    writer.write_packet(tags, SERIAL, PacketWriteEndInfo::EndPage, 0).ok()?;
    let mut granule = 0;
    let last = packets.len() - 1;
    for (index, packet) in packets.into_iter().enumerate() {
        granule += packet_samples(packet)?;
        let info =
            if index == last { PacketWriteEndInfo::EndStream } else { PacketWriteEndInfo::NormalPacket };
        writer.write_packet(packet.to_vec(), SERIAL, info, granule).ok()?;
    }
    Some(std::mem::take(writer.inner_mut()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(id: &[u8], body: &[u8]) -> Vec<u8> {
        let mut out = id.to_vec();
        out.push(0x80 | u8::try_from(body.len()).unwrap());
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn remuxes_a_live_recording_with_unknown_sizes() {
        let head = b"OpusHead\x01\x01\x38\x01\x80\xbb\0\0\0\0\0";
        let mut webm = element(&[0x1A, 0x45, 0xDF, 0xA3], &[]);
        webm.extend([0x18, 0x53, 0x80, 0x67, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        webm.extend(element(&[0x16, 0x54, 0xAE, 0x6B], &element(&[0xAE], &element(&[0x63, 0xA2], head))));
        webm.extend([0x1F, 0x43, 0xB6, 0x75, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        for byte in 0..3u8 {
            // Config 1 (SILK, 20 ms), um quadro por pacote.
            webm.extend(element(&[0xA3], &[0x81, 0, byte, 0x80, 0x08, byte]));
        }
        // Um bloco cortado no fim é ignorado.
        webm.extend([0xA3, 0x90, 0x81]);

        let ogg = opus_to_ogg(&webm).unwrap();
        let mut reader = ogg::PacketReader::new(std::io::Cursor::new(ogg));
        assert_eq!(reader.read_packet_expected().unwrap().data, head);
        assert!(reader.read_packet_expected().unwrap().data.starts_with(b"OpusTags"));
        for byte in 0..3u8 {
            let packet = reader.read_packet_expected().unwrap();
            assert_eq!(packet.data, [0x08, byte]);
            if byte == 2 {
                assert!(packet.last_in_stream());
                assert_eq!(packet.absgp_page(), 2880);
            }
        }
    }

    #[test]
    fn refuses_other_files() {
        assert_eq!(opus_to_ogg(b"OggS"), None);
        assert_eq!(opus_to_ogg(&[]), None);
        assert_eq!(opus_to_ogg(&[0xFF; 64]), None);
    }
}
