# 13. Settings backup and restore over Bluetooth

An X100VI and an X-T50 have each sent their [settings backup file](12-settings-file.md) to a client over Bluetooth and taken one back, without a cable. The X100VI's transfers are another project's report [Published: dialin-tools, X100VI fw 1.10 hardware report]; the X-T50's are measured here [Measured: X-T50 fw 1.32, 2026-11-17 to 2026-12-25]. No other body's transfer is recorded in this chapter.

How a client registers with the camera, the characteristics it uses, and the download and upload sequences are relayed from [other projects](#sources-and-their-limits), with what an X-T50 does differently noted beside them. The larger part of the chapter is first-hand, from an X-T50 with the newer, secure pairing: how a client [registered](#registering) and should read the identification number, what the camera sent in its [backups](#backup), [what it needs before it starts one](#what-an-x-t50-needs-before-a-backup), and [an unchanged restore, edited ones, and ones stopped partway](#what-the-x-t50-did). Bluetooth packet logs of XApp, Fujifilm's phone app, supply a few details, tagged as captured.

## Sources and their limits

| Source | What it supplies | Its evidence |
|--|--|--|
| [dialin-tools](https://github.com/maam00/dialin-tools/blob/848a651c926a44c6f7b5bc1d1f44b27e8a50b959/docs/FUJIFILM-PROTOCOL.md?plain=1#L308-L531) | Registration, the characteristics, backup and restore, the frame format | Hardware runs on one X100VI, firmware 1.10, which uses the basic pairing, 2026-10-09 to 2026-10-16. Each claim carries the project's own evidence label |
| [furble](https://github.com/gkoh/furble/blob/0cac22aacc3d9ef250be40849118af78a5f39f27/lib/furble/FujifilmSecure.cpp#L73-L141) | Secure registration | Code |
| [fuji-bridge](https://github.com/Th0rgal/fuji-bridge/blob/38fc4275574c2016a1f13ece13496b0ad1e9b452/docs/DEVELOPMENT.md?plain=1#L128-L146) | The backup download, secure registration, the bonded advertisement | The download is tested against a simulated body only; the advertisement is reported from an X100VI on firmware 1.32 |
| [fffw](https://github.com/tiredboffin/fffw/blob/ccee949884a6dad10095231441e4d608c10e59f0/ffbt/cfg/gatt-profiles-map.csv?plain=1#L1-L8) | Which GATT table each model and firmware carries, with each characteristic's flags and length | Tables extracted from firmware |
| [Fujifilm's X-T50 firmware page](https://www.fujifilm-x.com/global/?p=148580) | That firmware 1.30 changed the pairing procedure | Vendor notes, read 2026-11-16 |

dialin-tools reports that its restore sequence comes from its study of Fujifilm's own app, and fuji-bridge names classes inside Fujifilm's XApp for its download sequence; neither describes how it studied the app, and dialin-tools states that it includes no Fujifilm code or decompiled source. The flows below rest on dialin-tools' hardware runs, which used them, not on that study.

The X-T50 measurements rest on originals in the maintainers' private archive: the client's records and camera reports, the kept backups and the files sent, packet logs, and the notes kept of each run. [Source inventories](../evidence/README.md#source-inventories-without-a-package) identify them by archive revision and SHA-256. No sanitized package is published for them.

## Sequence on an X-T50

These are the steps as one X-T50 on firmware 1.32 took them. They summarize the sections they link to, which hold the evidence and the exceptions.

1. Register over a bond the phone already holds: read the identification number once, write it back with its fourth byte changed, and write the client name ([registering](#registering)).
2. Subscribe to transaction state, backup state, restore state, and `ad06c7b7`, without which the camera started no backup ([what an X-T50 needs before a backup](#what-an-x-t50-needs-before-a-backup)).
3. Request a backup, wait for backup state `01 00`, read the chunks, check the sum, and write the `03 00` result ([backup](#backup)).
4. Keep the backup as sent. In a copy of the expanded file, edit the [bank's record](12-settings-file.md#bank-records) in its [stored forms](12-settings-file.md#fields), change the [checksum](12-settings-file.md#checksum) to match, and compress it at zlib level 6 ([what the X-T50 did](#what-the-x-t50-did)).
5. Wait before the next request: one sent in the same second as a transfer's result was answered busy, and ones sent about 3 s after it were taken ([what the X-T50 did](#what-the-x-t50-did)).
6. Read what comes [before a restore](#restore), then request it, wait for restore state `01 00`, upload the frames, and write the `03 00` result ([restore sequence](#restore-sequence)). Accepted files ended with `05 00 FF FF` ([what the X-T50 did](#what-the-x-t50-did)).
7. Wait again, download the file, and compare it with the one sent, allowing for the [bytes that change on their own](12-settings-file.md#bytes-that-change-on-their-own).

## Two pairing profiles

Bodies use one of two registration schemes. In the **basic** profile the camera advertises a 4-byte key while it waits for a client, and the client presents that key on every connection; there is no operating-system bond. In the **secure** profile the phone bonds with the camera through the operating system, with a 6-digit code to compare, and the client then completes a handshake over the encrypted link. [Published: dialin-tools] [Published: furble]

| X-T50 firmware | Profile | Evidence |
|--|--|--|
| 1.01 | Basic: GATT table `76ab62` | [Published: fffw, firmware extraction] |
| 1.30 | "The procedure for pairing the camera with a smartphone is changed"; Bluetooth pairing then needs a phone with Bluetooth 4.2 or later | [Published: Fujifilm firmware notes] |
| 1.31 | Secure: GATT table `ad14d4`, which fffw records for the X-T5 4.30, X100VI 1.31, and X-S20 3.30 too | [Published: fffw, firmware extraction] |
| 1.32 | Not extracted. Its notes list only bug fixes | [Published: Fujifilm firmware notes] |

dialin-tools advises telling the profiles apart from the advertisement rather than from a firmware version, and furble's scanner does so. [Published: dialin-tools, code] [Published: furble]

## Advertisements

Manufacturer data carries company ID `0x04D8`. [Published: furble] [Published: dialin-tools, X100VI fw 1.10 hardware report]

| Camera state | Advertised | Evidence |
|--|--|--|
| Basic, **PAIRING REGISTRATION** | Manufacturer data `D8 04 02` and the 4-byte pairing key | [Published: dialin-tools, X100VI fw 1.10 hardware report] |
| Basic, off with Bluetooth on | The registered key again, in the clear, plus one more byte and service `731893f9-…` | [Published: dialin-tools, X100VI fw 1.10 hardware report] |
| Secure, pairing | Manufacturer data of company ID, a type byte, and a 5-byte tag furble calls the serial; service `a9d2b304-e8d6-4902-8336-352b772d7597` | [Published: furble] |
| Secure, bonded | Service `804daa8e-ffeb-4ab3-8e75-6edd7303208d` and a short tag | [Published: fuji-bridge, X100VI fw 1.32] |
| Secure, bonded, sought by furble | furble looks for a saved camera by the pairing service `123d8f06-62a1-4935-9322-833c531ee225` in its advertisement | [Published: furble] |

A basic body therefore broadcasts its registered key to anyone listening, and on that profile the key is the only credential a client presents. [Published: dialin-tools]

## Characteristics

Flags and lengths are from fffw's secure table `ad14d4`, the one it records for the X-T50 on firmware 1.31. Roles are dialin-tools' unless the row says otherwise; "used" means the characteristic took part in a backup or restore on its X100VI. All integers are little-endian.

| Service | Characteristic | Flags, length | Role | Evidence |
|--|--|--|--|--|
| `123d8f06-62a1-4935-9322-833c531ee225` | `f557d96b-8284-4667-8793-b971c1deca2a` | R/W 4 | Identification number, read and written back during secure registration | [Published: furble] [Published: fuji-bridge] |
| `123d8f06-…` | `85b9163e-62d1-49ff-a6f5-054b4630d4a1` | W 30 | Client name: UTF-8 and one NUL; the camera shows it | Used [Published: dialin-tools, X100VI fw 1.10 hardware report] |
| `123d8f06-…` | `aba356eb-9633-4e60-b73f-f52516dbd671` | W 4 | Pairing key on the basic profile, where it sits in service `91f1de68-dff6-466e-8b65-ff13b0f16fb8` | Used [Published: dialin-tools, X100VI fw 1.10 hardware report] |
| `4c0020fe-f3b6-40de-acc9-77d129067b14` | `11438c83-cfb0-4511-841b-759e0d2321c8` | R/Indicate 2 | Backup state: `01 00` ready, `00 00` busy | Used [Published: dialin-tools, X100VI fw 1.10 hardware report] |
| `4c0020fe-…` | `4b3a413c-230f-42bc-b3ed-b1db2eadee82` | R/Indicate 2 | Restore state: `01 00` ready, `00 00` busy | Used [Published: dialin-tools, X100VI fw 1.10 hardware report] |
| `4c0020fe-…` | `ad06c7b7-f41a-46f4-a29a-712055319122` | R/Notify 2 | Not established. An X-T50 notifies `01 00` on it about every 10 s and starts a backup only for a client subscribed to it; see [below](#what-an-x-t50-needs-before-a-backup) | [Measured: X-T50 fw 1.32, 2026-11-17]; flags [Published: fffw, firmware extraction] |
| `6514eb81-4e8f-458d-aa2a-e691336cdfac` | `f14e7a88-6f57-4872-a69b-b47ef3295c9b` | W 2 | Backup request: u16 `1`, the settings | Used [Published: dialin-tools, X100VI fw 1.10 hardware report] |
| `6514eb81-…` | `f1897eb9-a9aa-40f0-8ce6-2fa7915bc459` | W 2 | Restore request: u16 `1` | Used [Published: dialin-tools, X100VI fw 1.10 hardware report] |
| `af854c2e-b214-458e-97e2-912c4ecf2cb8` | `7f3400fe-17e7-4b80-8a0e-81b0343c1b49` | R/W 4 | Chunk size, u32; dialin-tools uses 120 | Used [Published: dialin-tools, X100VI fw 1.10 hardware report] |
| `af854c2e-…` | `051dd980-df9d-4472-a2e1-35811dd24ee1` | W 4 | File index, u32 `0` | Used [Published: dialin-tools, X100VI fw 1.10 hardware report] |
| `af854c2e-…` | `c922ac69-9480-4348-8f4b-9ee29bc30d1d` | R/W 44 | File information: a 40-byte UTF-8 name, zero-padded, then a u32 size | Used [Published: dialin-tools, X100VI fw 1.10 hardware report] |
| `af854c2e-…` | `ac0c799a-fa6c-4df5-bbc5-bb95cce7e6ea` | R/W 248 | File chunk: read during a backup, written during a restore | Used [Published: dialin-tools, X100VI fw 1.10 hardware report] |
| `af854c2e-…` | `68052e8a-fb91-404f-8847-0eb4be24308c` | W 2 | Transfer result: `00 00` failed, `02 00` cancel, `03 00` end | `03 00` used [Published: dialin-tools, X100VI fw 1.10 hardware report] |
| `af854c2e-…` | `2e27ed9f-5506-41cd-ba48-dac06669ad95` | Notify 4 | Transaction state: a u16 state, then a u16 sequence | Used [Published: dialin-tools, X100VI fw 1.10 hardware report] |
| Device Information | `2a24` | R | Model number string. An X-T50 returned `FF240001`, not the model's name, NUL-padded to 30 bytes | [Measured: X-T50 fw 1.32, 2026-12-07] |
| Device Information | `2a26` | R | Firmware revision string; it read `01.10` on the X100VI. An X-T50 returned `01.32`, NUL-padded to 30 bytes | [Published: dialin-tools, X100VI fw 1.10 hardware report] [Measured: X-T50 fw 1.32, 2026-12-07] |

dialin-tools never writes the firmware update, power control, movie record, or log transfer characteristics, nor `8b5ecf55-…`, which it says newer bodies use to identify the connecting app; it identifies itself only through the client name, and never as Fujifilm's app. [Published: dialin-tools, code] `8b5ecf55` isn't in table `ad14d4`. [Published: fffw, firmware extraction]

## Registering

**Basic profile** [Published: dialin-tools, X100VI fw 1.10 hardware report]:

1. With the camera in **PAIRING REGISTRATION**, find the advertisement carrying the key, connect, and discover services.
2. Write the key to `aba356eb`, with response.
3. Write the client name to `85b9163e`. The camera then shows the client as connected.
4. Subscribe to the state characteristics, waiting for each subscription to be confirmed; dialin-tools added the wait after a transfer failed.

To reconnect, repeat with the saved key; no registration is needed, across power cycles too. A client that skipped the key never got a ready backup state.

**Secure profile** [Published: furble] [Published: fuji-bridge]:

1. Connect to the camera while it advertises pairing, and bond through the operating system; the user compares the 6-digit code. dialin-tools relays that encrypted reads fail with "insufficient encryption" until the comparison completes. [Published: dialin-tools, relaying furble and fuji-bridge]
2. Read `f557d96b` (4 bytes) and write it back with its fourth byte set to `0x20`, for example `07 96 00 00` → `07 96 00 20`.
3. Write the client name to `85b9163e`, then subscribe as above. An X-T50 also needs a subscription to `ad06c7b7` before it starts a backup; see [what an X-T50 needs before a backup](#what-an-x-t50-needs-before-a-backup). [Measured: X-T50 fw 1.32, 2026-11-17]

Read `f557d96b` once. On an X-T50, a client that read it again after writing its reply left the camera's buttons unresponsive for as long as it stayed connected; the shooting screen stayed up, and when the client disconnected the screen went black for a moment and the buttons came back. Clients that read it once and wrote it once, XApp among them, left the buttons working on every connection where they were watched, including connections that were the phone's only one to the camera. Dropping that second read was the only change to the client between the last connection with unresponsive buttons and the first with working ones; XApp was connected to the camera too during that first one. [Measured: X-T50 fw 1.32, 2026-11-17]

The bond belongs to the phone's operating system: fuji-bridge reports using the bond an iPhone already holds from XApp without pairing again. [Published: fuji-bridge] Whether registering one client displaces another, and what a client must do when the camera forgets the bond, are untested in dialin-tools' account. [Published: dialin-tools]

On an X-T50, a client registered over an existing bond, which by the notes kept of the run XApp had made, and both then worked over that bond from the same phone. [Measured: X-T50 fw 1.32, 2026-11-16, 2026-11-17]

- The camera answered the client's first read of `f557d96b` without refusing it for encryption, and the client wrote its reply and its name. After the client was restarted and, by the same notes, the camera switched off and on, it registered again the same way.
- XApp's own backups the next day came back whole on two connections, each after the client had registered, and the client registered again after each. Bluetooth packet logs of those two connections show the link encrypted within 1 s of connecting and no pairing exchange. [Captured: X-T50 fw 1.32, 2026-11-17, Bluetooth packet logs of XApp] Registering the client didn't displace XApp, or XApp the client. Both ran on one phone, so this doesn't show what registering from a second phone does.

Three attempts by the same client to pair on its own, before XApp made that bond, didn't finish. By the same notes the bond had been cleared first; on which device isn't recorded. [Measured: X-T50 fw 1.32, 2026-11-16]

- In the first two, the notes kept of the run say, the link dropped about 1 s after the client's first encrypted read, of `f557d96b`, and the camera showed that pairing was canceled. The client's own record covers only the second: the read refused for lack of encryption, then no connection.
- In the third, by the same notes, the phone showed the 6-digit code. The client's record has the rest: the camera ended the link 31 s after the client sent that read, and the read came back refused for lack of encryption in the same second. Whether the code was confirmed on either device isn't recorded.
- What stopped each attempt isn't established.

## Backup

The download [Published: dialin-tools, X100VI fw 1.10 hardware report, several runs] [Published: fuji-bridge, simulated body]:

1. Subscribe to transaction state `2e27ed9f` and backup state `11438c83`.
2. Write `01 00` to the backup request `f14e7a88`.
3. Wait, up to 10 s in dialin-tools, for backup state `01 00`; `00 00` means busy.
4. Write chunk size u32 `120` to `7f3400fe`, then file index u32 `0` to `051dd980`.
5. On each transaction-state notification with state 1 or 2, read `ac0c799a`: a u16 sequence, a u32 length, and that many data bytes. The last chunk has sequence `0xFFFF`, and its data ends with a u16 sum of every data byte before it, which is transport framing, not file data.
6. On state 3, check the sum, read the file information `c922ac69`, and write `03 00` to the transfer result `68052e8a`, or `00 00` if the sum doesn't match.

What the X100VI sent [Published: dialin-tools, X100VI fw 1.10 hardware report]:

- A zlib stream, header `78 9C`, of 1,461–1,463 bytes, which expands to the 70,524-byte settings file. Of zlib levels 0–9, only level 6 reproduced all six captures byte for byte.
- File information gave the expanded size, not the number of bytes sent; the transport sum covers the bytes sent.
- 13 chunks, in about 3.3–3.7 s.
- The expanded file equals the USB download except at `0x47`: the identity string at `0x34` is one character shorter over Bluetooth.
- With the USB cable connected to a computer, backup state stayed `00 00`; after unplugging, backups worked. The cause isn't established.
- Once, no ready notification came, and reading chunks anyway gave a bad sum. The cause isn't established.

What the X-T50 sent [Measured: X-T50 fw 1.32, 2026-11-17]:

- After the client wrote `03 00` to the transfer result, one more transaction state, `05 00 FF FF`, which none of the sources above describes; dialin-tools gives `03 00 FF FF` as the last. It came at the end of all 17 complete backups. [Measured: X-T50 fw 1.32, 2026-11-17] In two Bluetooth packet logs of XApp's backups it followed the camera's response to that write. [Captured: X-T50 fw 1.32, 2026-11-17, Bluetooth packet logs of XApp]
- One chunk more than an upload of the same stream has frames. In both logs of XApp's backups the chunk size written was 120, and the camera sent 16 chunks: sequence 0 to 13 with 120 bytes each, sequence 14 with the stream's remaining bytes, then sequence `0xFFFF` with 2 bytes, the sum alone. [Captured: X-T50 fw 1.32, 2026-11-17, Bluetooth packet logs of XApp] The last frame of an [upload](#restore) carries the remaining bytes and the sum together, so the same stream goes back in 15.
- 57 backups were kept from 2026-11-17 to 2026-12-25, two of them taken from Bluetooth packet logs of XApp's backups. They hold 56 different streams, of 1,678–1,860 bytes; two backups taken 39 s apart were identical. Each stream was expanded and recompressed at zlib levels 0–9 with a 32 KB window, memory level 8, and the default strategy: level 6 reproduced all 56 byte for byte, and no other level reproduced any. [Measured: X-T50 fw 1.32, 2026-11-17 to 2026-12-25]
- 35 backups, 16 chunks each, can be timed from one client's records, because another request followed each on the same connection. They took 2.6–3.2 s, from the backup request to the camera's acknowledgment of the client's `03 00`; the 31 that a restore request followed took 2.6–3.0 s. 23 uploads of 15 frames that ended normally and that a timed request followed took 1.8–2.2 s, from the restore request to the same point. All were timed by that client's own clock, on one iPhone. These times leave out the client's wait between one transfer and the next request: 3.0–3.2 s 54 times and 15–50 s four times, and the camera was ready each time. [Measured: X-T50 fw 1.32, 2026-11-17 to 2026-12-07] XApp's two backups took 2.7 s each. [Captured: X-T50 fw 1.32, 2026-11-17, Bluetooth packet logs of XApp]
- The bank records, C1–C7, of one backup of 2026-11-17 were byte-identical to a USB download taken 13 hours earlier. The rest differed at `0x47`, where the serial-number field at `0x34` is one character shorter over Bluetooth, as on the X100VI; at `0xEC`, `0xF0`–`0xF1`, `0x104`, the checksum, `0x931`–`0x933`, `0x8589`–`0x858A`, and scattered bytes between `0xEA10` and `0xEB02`; and at [bytes that change on their own](12-settings-file.md#bytes-that-change-on-their-own). The phone was paired with the camera again between the two downloads. What the other differences hold isn't established.

### What an X-T50 needs before a backup

On an X-T50 at firmware 1.32, with the secure profile, the camera started a backup only on connections whose client had subscribed to `ad06c7b7` in the state service. [Measured: X-T50 fw 1.32, 2026-11-17]

Every client registered as above on a bond the phone already held, subscribed to transaction state, backup state and restore state, and followed the download sequence above. It sent the request 3 s or more after registering; on one connection without the subscription, the delay wasn't recorded.

- **Subscribed to `ad06c7b7`:** 16 of 16 connections got backup state `01 00` straight after the request and a whole file: 16 chunks of a zlib stream with header `78 9C`, 1,760–1,765 bytes, expanding to a 70,524-byte X-T50 settings file. The client never wrote to `ad06c7b7`. On two of the connections, nothing else preceded the request: the registration, the four subscriptions, and reads of the Device Information model and firmware strings.
- **Not subscribed:** none of 11 connections got any backup state within 10 s of the request. Six sent only the registration, the three subscriptions and the Device Information reads. The other five added, in various combinations, subscriptions to other characteristics in the state service, reads across the camera's services, and writes to three characteristics in service `4e941240-d01d-46b9-a5ea-67636806830b`. None of it started a backup.
- The client name's value made no difference.
- With the camera's Q menu open, a subscribed client's backup request got backup state `00 00` and nothing more within 10 s. Back on the shooting screen, the next request, 25 s later on a new connection, got `01 00` at once. One attempt; whether other menus do the same isn't established.
- The camera notified `01 00` on `f9150137`, in the state service, only to clients subscribed to it and to `ad06c7b7`, and then only on the first of a run of such connections; after the camera was switched off and on, it notified again. On 5 connections subscribed to `f9150137` but not `ad06c7b7`, it never did.

After the first three connections with the subscription, the camera was switched off and on before each change to what the client sent. All 16 connections with the subscription and the last 5 without it were each checked to be the phone's only connection to the camera: none was open before the client connected. After all 16 and 3 of the 5, the phone's connection also closed within 300 ms of the client disconnecting.

In two Bluetooth packet logs of XApp, the camera notified `01 00` on `ad06c7b7` within 0.1 s of XApp subscribing, then about every 10 s until the connection ended. After most of those notifications, XApp wrote 23 bytes to `0f36ec14-29e5-411a-a1b6-64ee8383f090`, write-only and 23 bytes long in service `3b46ec2b-48ba-41fd-b1b8-ed860b60d22b`. [Captured: X-T50 fw 1.32, 2026-11-17, Bluetooth packet logs of XApp] [Published: fffw, firmware extraction] A client that never wrote there still got its backup.

Why the camera wants the subscription, what the 23 bytes are, and whether other secure-profile bodies want the subscription too, isn't established.

## Restore

Before you send a file, note what this chapter shows and what it doesn't. Apart from the first point, which is how the transfer works, all of it is one X-T50 on firmware 1.32.

- A restore sends the entire [settings file](12-settings-file.md), with every bank and the settings outside them, not one bank ([frames](#restore-sequence)).
- Backups taken after the camera was switched off and on show edits of C1 and C7 kept ([what the X-T50 did](#what-the-x-t50-did)). No kept backup shows that for edits of C2–C6, or for a restore that edited several banks ([not established](#not-established)).
- One upload with the checksum off by one ended in a different state from the accepted ones, and a download afterwards held the original checksum. Whether the camera refused the file isn't established ([checksum](12-settings-file.md#checksum)).
- The camera held its file, apart from [bytes that change on their own](12-settings-file.md#bytes-that-change-on-their-own), in each recorded case where the client stopped or didn't finish, or the upload stopped on its own ([uploads that didn't finish](#uploads-that-didnt-finish)).
- It isn't established what happens if the camera loses power during a restore, what it keeps if an upload that edits several banks stops partway, how it answers a wrong transport sum, and how any other body with the secure profile answers an edited file ([not established](#not-established)).

### Restore sequence

The upload is the download in reverse, one acknowledged frame at a time. dialin-tools ran it on its X100VI with the camera's own fresh backup sent back unchanged, and once with an edited file. [Published: dialin-tools, X100VI fw 1.10 hardware report]

| # | Client | Camera |
|--|--|--|
| 0 | Subscribe to transaction state `2e27ed9f` and restore state `4b3a413c` | |
| 1 | Write `01 00` to the restore request `f1897eb9` | |
| 2 | | Indicates restore state; dialin-tools writes `02 00` (cancel) if none arrives in 10 s |
| 3 | Require restore state `01 00`; on `00 00` (busy), write `02 00` | |
| 4 | Write chunk size u32 `120` to `7f3400fe` | |
| 5 | Write file index u32 `0` to `051dd980` | |
| 6 | Write file information to `c922ac69`: `backup.dat`, zero-padded to 40 bytes, then a u32 size equal to the bytes to be sent | |
| 7 | | Notifies transaction state 1 |
| 8 | Write each frame to `ac0c799a`, with response | Notifies the transaction state after every frame |
| 9 | On state 2, send the next frame | |
| 10 | After the last frame, on state 3, write `03 00` to `68052e8a`, with response | |
| 11 | On state 0, write `00 00`: the restore failed | |

Each frame is a u16 sequence, a u32 size, the data, and a u16 trailer. Every frame but the last carries the next 120 bytes of the file, sequence 0, 1, 2…, size 120, and trailer `00 00`: 128 bytes. The last has sequence `0xFFFF` and carries the remaining 1–120 bytes followed by the u16 sum of every byte uploaded, size remaining + 2, and that sum again as its trailer: at most 130 bytes, which needs an ATT MTU of at least 133. "File" means the bytes sent, the compressed stream. A 1,463-byte stream went as twelve 128-byte frames and a 33-byte last frame. [Published: dialin-tools, X100VI fw 1.10 hardware report; the 130-byte bound and a file whose length is a multiple of 120, code]

What the X100VI did [Published: dialin-tools, X100VI fw 1.10 hardware report]:

- **Unchanged file, 2026-10-13:** restore state `01 00`, all 13 frames acknowledged, final transaction state `03 00 FF FF`. An immediate Bluetooth download equaled the file sent, and a later USB read found all seven banks intact. The camera's screen wasn't watched, and no power cycle was confirmed.
- **Edited file, 2026-10-16:** C7's name changed, and the owner saw the new name in the camera's menu; C1–C6 were recorded unchanged. Whether the change survived a power cycle wasn't checked.

### What the X-T50 did

The accounts below name each check a restore had, because none stands in for another: `05 00 FF FF` shows only that the upload ended normally, a later download what the file then held, a USB read what the bank properties give, the camera's menu what the camera displays, a photo what it shot with, and a download after the camera was switched off and on what it kept.

An X-T50 at firmware 1.32, with the secure profile, took back its own unchanged backup twice, each time over the connection that had just downloaded it, by the sequence above. [Measured: X-T50 fw 1.32, 2026-11-17]

- Restore state `01 00`, then transaction state `01 00 00 00` after the file information.
- 15 frames for 1,761 and 1,762 bytes: fourteen of 128 bytes and a last of 91 or 92. The camera answered each of the first fourteen with state 2, its second u16 counting 1 to 14, and the last with `03 00 FF FF`; no state 2 came for the last frame.
- After the client's `03 00` result, `05 00 FF FF`, as at the end of a backup.
- The second time, a download over the same connection 3.1 s later returned C1–C7 byte-identical to the file sent. Outside the bank records only `0xF724` and `0xF727` differed, both among the [bytes that change on their own](12-settings-file.md#bytes-that-change-on-their-own). After the first restore, the owner found the camera and C1–C7 as they were. The camera wasn't switched off and on before either check.
- A request that followed a transfer's result in the same second was answered busy. A restore request sent in the same second as the backup's `03 00` got restore state `00 00` once and nothing more within 10 s; sent 3.2 s after it, on the two connections above, it got `01 00` at once. A backup request sent in the same second as a restore's `03 00` got backup state `00 00`; sent 3.1 s after it, `01 00`. Between the refused and the accepted runs, the only change was that wait. How short a wait is enough isn't established. dialin-tools' command line waits 3 s before the restore that follows its safety backup, and 1.5 s between other transfers. [Published: dialin-tools, code]

The same X-T50 took two edited files, and kept each edit through a power cycle. The first changed one character of C7's name. [Measured: X-T50 fw 1.32, 2026-11-17]

- The client took a backup, changed one character of C7's name in the expanded file and the checksum by the same amount (the two bytes `0x111EA` and `0x108`), and compressed the result at zlib level 6: a 1,761-byte stream of its own, not the camera's. It restored that over the same connection 3.2 s after the backup, by the sequence above: restore state `01 00`, 15 frames, `03 00 FF FF`, then `05 00 FF FF` after the client's `03 00`.
- A download over the same connection 3.2 s later returned C1–C7 byte-identical to the edited file. Outside the bank records only `0xF724` differed.
- The camera was switched off and on. A backup over a new connection again returned C1–C7 identical to the edited file, with only `0xF6BC`–`0xF6BD` and `0xF724` differing outside them; the camera's menu showed the new name, and so did a read of C7's name over USB.
- The edit put back a character the owner had just changed in the camera's menu, and the checksum rule had been checked on that menu change first ([checksum](12-settings-file.md#checksum)).

The second changed C7's Sharpness one step, from −2 to −1, after the owner had set −2 in the camera's menu. [Measured: X-T50 fw 1.32, 2026-11-17]

- The client took a fresh backup, changed the byte at C7 + `0x76` from 6 to 5 and the checksum by −1 (the two bytes `0x11076` and `0x108`), compressed the result at zlib level 6, and restored it 3.2 s after the backup, with the same answers as the rename.
- Apart from `0xF724`, the file sent was byte-identical to a backup the camera had sent with C7's Sharpness at −1, before the menu change.
- A download 3.2 s after the restore returned C1–C7 identical to the file sent; outside them only `0xF724` differed. The camera's menu showed −1, and a USB read of `0xD1A0` with C7 selected gave `F6 FF`, −10, which is −1 [signed and ×10](03-encodings.md#0xd19d--0xd19e--0xd19f--0xd1a0--0xd1a2-tones-color-sharpness-clarity); before the edit it had given `EC FF`, −20.
- The camera was switched off and on. Its menu still showed −1, and a backup over a new connection returned C1–C7 identical to the file sent, with only `0xF6BC`–`0xF6BD` and `0xF724`–`0xF725` differing outside them.

It took ten of C7's settings changed at once, as a USB write of each bank property stores them, and kept them through a power cycle. [Measured: X-T50 fw 1.32, 2026-11-22]

- The client took a fresh backup and changed C7's Film Simulation, Grain, White Balance, both white balance shifts, Highlight and Shadow Tone, Color, High ISO NR and Clarity to the [stored forms](12-settings-file.md#fields) of new values: eleven bytes from C7 − `0x12` to C7 + `0x7F`, some of them inside C6's `0x400` block, and the checksum by the [incremental rule](12-settings-file.md#checksum). It compressed the result at zlib level 6 and restored it 3.1 s after the backup, with the same answers as the edits above.
- A download over the same connection straight after returned the file sent apart from `0xF724`.
- A USB read of each of C7's bank properties gave the value the edit stored, in its [encoding](03-encodings.md); Dynamic Range, Kelvin, image size and quality, and the settings left alone read as before. The owner found the new settings in the camera's menu.
- The camera was switched off and on. A backup over a new connection returned C1–C7 identical to the file sent. Outside them, besides `0xF6BC`–`0xF6BD` and `0xF724`, `0x90F` and `0xF727` had changed, and the checksum had followed `0x90F` ([bytes that change on their own](12-settings-file.md#bytes-that-change-on-their-own)).
- A restore of the backup taken before the edit put C1–C7 back, read back over the same connection and again over a new one.

It took the same ten settings with C7's name replaced, and kept both through a power cycle. [Measured: X-T50 fw 1.32, 2026-11-22]

- The edit also replaced a 16-character name with a 15-character one in the name's [stored form](12-settings-file.md#fields): the new ASCII from C7 + `0x1EA` and `00` at the old name's last character. The checksum's change carried from `0x108` into `0x109`. Restored 3.0 s after the backup, with the same answers.
- A download over the same connection straight after returned the file sent apart from `0xF724`, and a USB read of `0xD18D` with C7 selected gave the new name.
- The camera was switched off and on. A backup over a new connection returned C1–C7 identical to the file sent; outside them only `0xF6BC`–`0xF6BD` and `0xF724` differed.
- A restore of the backup taken before the edit put C1–C7 back, name included, read back over the same connection.

It took a change of C7's Dynamic Range from Auto to DR400 with C7 at ISO 800, together with eleven more settings and a new name, and kept it through a power cycle. [Measured: X-T50 fw 1.32, 2026-11-25]

- C7's ISO had been set to 800 in the camera, and the file stored it as `15` at C7 + `0xA2` ([fields](12-settings-file.md#fields)). Over USB an X-T50 bank takes DR400 at ISO 500 and above ([ISO gating](04-custom-slots.md#iso-gating)).
- The client took a fresh backup, changed C7 + `0x71` from `00` (Auto) to `03` (DR400) and the other settings to the [stored forms](12-settings-file.md#fields) of new values, replaced a 16-character name with a 13-character one, and changed the checksum by the [incremental rule](12-settings-file.md#checksum). Restored 3.2 s after the backup: restore state `01 00`, 15 frames, `03 00 FF FF`, then `05 00 FF FF`.
- A download over the same connection straight after returned the file sent apart from `0xF724`. A backup over a new connection 2 min later held C7 at DR400 and ISO 800 with every value written, and a USB read of `0xD190` with C7 selected 9 min after the restore gave `400`, and each of C7's other bank properties the value written.
- The camera was switched off and on. Two backups over new connections returned C1–C7 identical to that later backup; outside them, besides `0xF6BC`–`0xF6BD` and `0xF724`, `0x90F` and `0xF6BE` had changed, and the checksum had followed `0x90F`.

It took a recipe written into C1, and kept it through a power cycle. [Measured: X-T50 fw 1.32, 2026-11-26]

- The client took a fresh backup and changed ten of C1's settings to the [stored forms](12-settings-file.md#fields) of new values, at C1's offsets ([bank records](12-settings-file.md#bank-records)), and replaced a 23-character name with a 13-character one. One changed byte, C1 − `0x12` (white balance), lies before every bank record; every other change lay in C1's record, apart from the checksum, changed by the [incremental rule](12-settings-file.md#checksum). Restored 3.1 s after the backup: restore state `01 00`, 15 frames, `03 00 FF FF`, then `05 00 FF FF`.
- A download over the same connection straight after returned the file sent apart from `0xF724`–`0xF725`, and a USB read with C1 selected gave the new name and each written value.
- A backup over a new connection about 50 s later returned C1–C7 identical to the file sent. The restore's connection stayed up until the client closed it for that backup, so the camera hadn't been switched off between.
- The camera was switched off and on. A backup over a new connection returned C1–C7 identical to the file sent; outside them only `0xF6BC`–`0xF6BD` and `0xF724`–`0xF725` differed.

It took a change of C7's D-Range Priority from Off to Weak with C7 at ISO 800, and photos taken on C7 straight after carried the new settings. [Measured: X-T50 fw 1.32, 2026-12-07]

- C7 was the shooting bank, set to ISO 800 in the camera. The client changed C7 + `0x73` from `04` (Off) to `03` (Weak), five other settings, and the name, and wrote no Highlight or Shadow Tone. Restored: 15 frames, `03 00 FF FF`, then `05 00 FF FF`; a download over the same connection returned the file sent apart from `0xF724`.
- A USB read with C7 selected gave `0xD191` = 1 and each written value; Dynamic Range, Highlight Tone, and Shadow Tone read as before.
- A photo taken on C7 25 s after the restore, with no bank switch, recorded the pushed film simulation, grain, white balance and shift, and Color, and the priority in its [JPEG tags](10-jpeg-recipes.md); so did one taken after switching to another bank and back. A restore into the shooting bank took effect without the bank being reselected.
- The camera was switched off and on. A backup over a new connection returned C1–C7 identical to the file sent; outside them `0x90F`, `0xE9A`–`0xEB6`, `0xF6C2`–`0xF6C5`, `0xF71E`, and `0xF728` had also changed, besides `0xF6BC`–`0xF6BD` and `0xF724`, with the two photos taken in between. The checksum had followed `0x90F` and `0xE9A`–`0xEB6`, and not the rest.

It took C7's ISO written through the file, alone and then with a recipe that needs the higher ISO, and kept it through a power cycle each time. [Measured: X-T50 fw 1.32, 2026-12-07]

- C7 had been saved at ISO 125 in the camera. The client took a fresh backup and changed C7 + `0xA2` from `26` to `13`, ISO 500 in the [ISO codes](12-settings-file.md#fields), and the checksum by the [incremental rule](12-settings-file.md#checksum), which carried into `0x109`. It changed nothing else, and left C7 + `0xA5` as it was. Restored 3.1 s after the backup: restore state `01 00`, 15 frames, `03 00 FF FF`, then `05 00 FF FF` after the client's `03 00`.
- A download over the same connection straight after returned the file sent apart from `0xF724`. The owner then read ISO 500 for C7 in the camera's menu.
- The camera was switched off and on. A backup over a new connection returned C1–C7 identical to the file sent; outside them only `0xF6BC`–`0xF6BE` and `0xF724` differed.
- A restore of the backup taken before the edit, over a new connection, ended `05 00 FF FF`, and a download straight after returned C1–C7 identical to that backup.
- A second run made the same raise in one restore with eight of C7's other settings and its name: Dynamic Range from Auto to DR400, which over USB a bank takes at ISO 500 and above ([ISO gating](04-custom-slots.md#iso-gating)), D-Range Priority from Weak to Off, the film simulation, white balance from Auto White Priority to Color temperature with that mode's shift, Highlight and Shadow Tone, and a 13-character name over a 7-character one. Restored 3.1 s after the backup, with the same answers; the download straight after returned the file sent apart from `0xF724`, and the owner read ISO 500 for C7 in the menu.
- A photo taken on C7 between that restore and the power cycle recorded ISO 500, and in its [JPEG tags](10-jpeg-recipes.md) a manual Dynamic Range of 400 (`0x1402` = 1, `0x1403` = 400), none of `0x1443`–`0x1445`, and the film simulation, white balance, Kelvin value, shift, and tones written.
- The camera was switched off and on. A backup over a new connection returned C1–C7 identical to the file sent; outside them `0xF6BC`–`0xF6BD`, `0xF6C2`–`0xF6C5`, `0xF71E`, `0xF724`, and `0xF728` differed, all in the spans the checksum leaves out, and the checksum read as sent ([bytes that change on their own](12-settings-file.md#bytes-that-change-on-their-own)). A restore of the backup taken before the edit ended `05 00 FF FF` and put C1–C7 back.
- `0x92C`, which took the ISO set on the shooting screen in the ISO surveys ([fields](12-settings-file.md#fields)), read the same in every download of both runs.
- Apart from putting the backup back, these two runs wrote only one ISO change: C7 from 125 to 500. They didn't try AUTO, L, or H values, other standard values, a lower value, or a bank other than C7, or DR200 or DR400 in a file whose ISO stays below its floor. Later restores, below, changed the ISO codes of C1 and C3, down as well as up.

The restores of 2026-12-07 and 2026-12-08 in the accounts that follow, and those of 2026-12-13 to 2026-12-15 and 2026-12-20 to 2026-12-25 after them, were made by a client that keeps, for each one, the backup it took first and the file it sent. Each file sent differed from its backup only in the settings and names of the banks it edited and in the checksum, changed by the [incremental rule](12-settings-file.md#checksum) over all of them. After the upload it downloads the file again and compares it with the file sent. Every byte has to match apart from `0xEC`, `0xF0`–`0xF1`, `0x90F`, `0x910`, `0xF6BC`–`0xF6BE`, `0xF6C2`–`0xF6C5`, `0xF71E`, `0xF724`–`0xF725`, and `0xF727`–`0xF728`, all among the [bytes that change on their own](12-settings-file.md#bytes-that-change-on-their-own), and the checksum has to fit the file it arrives with. None of those bytes lies in C1–C7, so the banks are compared byte for byte. Each restore passed that comparison unless its account says otherwise. The download, the camera's answers during the upload, and the waits weren't kept. The client closes its connection after the comparison, so a later backup came over a new connection.

It took changes of Dynamic Range and D-Range Priority written into banks whose file stored AUTO1. [Measured: X-T50 fw 1.32, 2026-12-07]

- C7's backup held `01` at C7 + `0xA2` and + `0xA5`, AUTO1 in the [ISO codes](12-settings-file.md#fields), `03`, DR400, at + `0x71`, and `03`, Weak, at + `0x73`. The client changed + `0x71` to `00`, Auto, and + `0x73` to `04`, Off, with eight more settings and a 7-character name over a 24-character one, and left both ISO bytes alone. The next backup, 55 s later, returned C1–C7 identical to the file sent; outside them only `0xF724` differed.
- From that backup the client changed C7 + `0x71` from `00` to `03`, DR400, with six more settings and the name. The next backup, 10 min later, returned C1–C7 identical to the file sent; outside them only `0xF6BC`–`0xF6BD` and `0xF724` differed. A later restore changed seven of C7's settings and the name, and left DR400 and AUTO1 in place; the next backup, 80 s after its own, held C7 as sent.
- C3 also stored AUTO1. The client changed C3 + `0x71` from `00` to `02`, DR200, with twelve more settings and a 17-character name over a 14-character one. The next backup, 58 s later, returned C1–C7 identical to the file sent; outside them only `0xF724` differed.
- C4 stored AUTO1 too. The client changed C4 + `0x71` from `03` to `02`, DR200, with ten more settings, the film simulation to ACROS among them, and a 15-character name over a 14-character one: the first edit of C4. The next backup, 69 s later, equaled the file sent byte for byte.
- D-Range Priority was changed only from Weak to Off, and only in C7. No ISO code was changed. No photo and no power cycle is recorded after these restores, and neither is what the camera showed.

It took C3's white balance changed from Auto to Color temperature, with a Kelvin value and that mode's shift. [Measured: X-T50 fw 1.32, 2026-12-07]

- The restore into C3 above changed C3 − `0x12` from `00` to `0A`, the u16 at − `0x74` from 5500 (`7C 15`) to 4500 (`94 11`), and the Color temperature entry's [shift](12-settings-file.md#white-balance-shifts) from 0, 0 to R −1, B −3 (+ `0x8` from `09` to `0A`, + `0xA` from `09` to `0C`). All were in the one file, and the next backup held them as sent.

It took two edits of C5. [Measured: X-T50 fw 1.32, 2026-12-07 to 2026-12-15]

- On 2026-12-07 C5's backup held `13`, ISO 500, at C5 + `0xA2`. The client changed C5 + `0x71` from `03`, DR400, to `02`, DR200, with nine more settings and a 13-character name over a 15-character one, and left the ISO alone. The next backup, 55 s later, returned C1–C7 identical to the file sent; outside them only `0xF724` differed.
- On 2026-12-08 the client changed C5 + `0x71` from `02` back to `03`, still at ISO 500, with eleven more settings and an 11-character name over a 13-character one. The next backup, 4 h 28 min later, returned C1–C7 identical to the file sent; outside them only `0xF6BC`–`0xF6BE` and `0xF724` differed. C5 read the same in every later backup kept through 2026-12-15.
- No power cycle is recorded between either restore and the backups after it, and what the camera showed for C5 wasn't recorded.

It took C1's ISO written through the file: raised from 160 to 500, put back to 160, and raised again with a monochrome recipe. [Measured: X-T50 fw 1.32, 2026-12-07, 2026-12-08]

- C1's backup held `27`, ISO 160, at C1 + `0xA2`, `03`, DR400, at + `0x71`, and `03`, Weak, at + `0x73`. The file the client had sent to C7 80 s earlier held AUTO2, `02`, at C1 + `0xA2` and + `0xA5`, and the same `03` and `03`. Of C1's bytes only the two ISO ones had changed, and no kept restore had written them. Over USB a bank refused DR400 at ISO 125 and 250, and every write to D-Range Priority at ISO 125 ([ISO gating](04-custom-slots.md#iso-gating)).
- The client changed C1 + `0xA2` to `13`, ISO 500, and + `0x73` to `04`, Off, with three more settings and a 13-character name over a 7-character one, and left DR400 in place. The next backup, 5 min 15 s later, returned C1–C7 identical to the file sent; outside them `0x90F`, `0x910`, `0xF6BC`–`0xF6BD`, `0xF724`–`0xF725`, and the checksum differed.
- From that backup the client put back every byte of C1 the first restore had changed, so the file it sent held DR400 and D-Range Priority Weak beside ISO 160 again. The next backup, 89 s later, returned C1–C7 identical to the file sent, and so to the backup before the raise; outside them `0x910`, `0xF724`–`0xF725`, and the checksum differed.
- A third restore changed C1 + `0xA2` from `27` to `13` again, + `0x71` to `02`, DR200, and + `0x73` to `04`, Off. In the same file it changed the film simulation to Monochrome (+ `0x61` to `09`) and [Monochromatic Color](12-settings-file.md#fields) from 0 on both axes to warm–cool +2 (+ `0x6D` from `12` to `10`) and magenta–green −1 (+ `0x6F` from `12` to `13`), with ten more settings and a 24-character name over a 7-character one. The next backup, 3 min 11 s later, returned C1–C7 identical to the file sent; outside them only `0xF724` differed.
- On 2026-12-08 two more restores each changed twelve of C1's settings and its name, and left ISO 500 and the two Monochromatic Color bytes in place. The client's own comparison is the only check of either: by the next backup, more than 4 h after each, C1 held other values that no kept restore had written.
- C1 + `0xA5` read `03` beside both fixed values and wasn't written. No power cycle and no photo is recorded after these restores, and neither is what the camera showed for C1.

A USB read of every bank after the restores of 2026-12-07 agreed with the last Bluetooth backup before it. [Measured: X-T50 fw 1.32, 2026-12-07]

- The read came 3 min 43 s after that backup, with an upload into C2 that the client didn't finish in between (below). For each of C1–C7 the 23 bank properties and the name gave what the backup stores, by the [stored forms](12-settings-file.md#fields). C1, C3, C4, C5, and C7 were as last sent, C2 as before the uploads aimed at it, and no kept restore had edited C6.
- With C1 selected, `0xD192` gave `6`, Monochrome, `0xD193` gave `20` and `0xD194` −10, which are +2 and −1 at the properties' [×10 scale](03-encodings.md#0xd193--0xd194-monochromatic-color), `0xD190` gave `200`, and `0xD191` gave `0`, Off.
- With C3 selected, `0xD199` gave `0x8007`, Color temperature, `0xD19C` gave `4500`, `0xD19A` −1, `0xD19B` −3, and `0xD190` `200`. `0xD190` gave `200` for C4 and C5 and `400` for C7, and `0xD191` gave `0` for each.
- ISO has no bank property, so the read doesn't cover it.

It took C3's ISO written through the file: raised from 125 to 500, put back to 125, and raised from 160 to 250. [Measured: X-T50 fw 1.32, 2026-12-13, 2026-12-15]

- C3 had been set to ISO 125 in the camera. Its backup held `26` at C3 + `0xA2` and `02`, DR200, at C3 + `0x71` ([fields](12-settings-file.md#fields)). The client changed C3 + `0xA2` to `13`, ISO 500, and C3 + `0x71` to `03`, DR400, which over USB a bank takes at ISO 500 and above ([ISO gating](04-custom-slots.md#iso-gating)). The same file changed ten more of C3's settings, replaced a 17-character name with a 13-character one, and changed the checksum by the [incremental rule](12-settings-file.md#checksum). The next backup, 36 s after the first, returned C1–C7 identical to the file sent; outside them only `0xF724` differed.
- From that backup the client put back every byte the first restore had changed: ISO 125, DR200, the ten settings, and the name. The next backup, 163 s later, held `26` and `02` in C3. C1–C7 differed from the file sent only at C3 + `0x61`, the film simulation, which no kept restore had written in between; outside them `0x90F`, `0xF724`–`0xF725`, and the checksum differed.
- On 2026-12-15 C3 had been set in the camera to ISO 160 and Dynamic Range Auto, and its backup held `27` and `00`. The client changed C3 + `0xA2` to `10`, ISO 250, and C3 + `0x71` to `02`, DR200, which over USB a bank takes at ISO 250 and above, with nine more settings and the name. The next backup, 104 s later, returned C1–C7 identical to the file sent; outside them `0x90F`, `0x910`, `0xF6BC`–`0xF6BD`, and the checksum differed.
- C3 + `0xA5` read `03` throughout and wasn't written. No AUTO, L, or H code was written, and no bank but C3. No power cycle between a restore and the backup after it is recorded, and what the camera's screens showed for C3 on 2026-12-13 wasn't recorded.

Its file kept DR200 for a bank whose ISO was set below 250 in the camera, and it took restores that left the two together. [Measured: X-T50 fw 1.32, 2026-12-13, 2026-12-14, 2026-12-15]

- Over USB a bank takes DR200 at ISO 250 and above, and refuses it at ISO 125 ([ISO gating](04-custom-slots.md#iso-gating)). Three times C3's ISO was changed in the camera while C3 + `0x71` held `02`, DR200: from AUTO1 to 125 between a file the client sent on 2026-12-08 and the first backup of 2026-12-13, from 125 to 160 before the first backup of 2026-12-14, and from 250 to 160 between two restores on 2026-12-15. Each time, the next backup differed from the file last sent, in C3, only at + `0xA2`, and at + `0xA5` for the change from AUTO1; + `0x71` still held `02`.
- The put-back of 2026-12-13 above sent DR200 beside ISO 125, and two more restores that day changed other settings of C3 and left `26` and `02` in place.
- The first backup of 2026-12-14 held `27` and `02` for C3, ISO 160 beside DR200. A restore then changed eleven of C3's settings and its name and left + `0x71` and + `0xA2` as they were. By the notes kept of the run, the camera showed C3 at DR100 before that restore and after it.
- C3 was then set to AUTO1 in the camera, and the next backup held `01`, DR100, at + `0x71`. Whether the owner set DR100 then isn't recorded.
- On 2026-12-15, with C3 at ISO 160 and `02` stored again, a restore changed + `0xA2` from `27` to `10`, ISO 250, left + `0x71` alone, and changed thirteen more settings and the name. No backup was taken after that, so no kept file shows what C3 held once the camera had been switched off and on. The notes kept of the run record that C3 was looked at in the camera then and found as expected, without what the camera showed.
- What a photo taken on a bank that stores DR200 below ISO 250 records, and what `0xD190` reads for it over USB, weren't checked. Among this client's kept backups, DR400 beside a fixed ISO below 500 was seen only in C1 on 2026-12-07, above, with D-Range Priority on, and neither value was seen beside an L code.

It took DR200 written into a bank whose file stored AUTO1, and into one that stored AUTO2. [Measured: X-T50 fw 1.32, 2026-12-14, 2026-12-15]

- C3's backup held `01` at C3 + `0xA2` and + `0xA5`, AUTO1 in the [ISO codes](12-settings-file.md#fields), and `01`, DR100, at + `0x71`. The client changed + `0x71` to `02`, DR200, with nine more settings and the name, and left both ISO bytes alone. The next backup, the next day, held C3 as sent apart from + `0x71`, + `0xA2`, and + `0xA5`, which the owner had changed in the camera in between.
- C2's backup held `02` at C2 + `0xA2` and + `0xA5`, AUTO2, and `03`, DR400, at + `0x71`; how C2 came to hold DR400 isn't recorded. The client changed + `0x71` to `02` with nine more settings and a 13-character name over a 23-character one, and left both ISO bytes alone: the first edit of C2 it took. The next backup, 15 min later, returned C1–C7 identical to the file sent apart from C3's ISO code, changed in the camera in between; outside them `0x90F`, `0x910`, `0xF6BC`–`0xF6BD`, `0xF724`, and the checksum differed.
- Over USB a bank reported at AUTO1 took DR200 and DR400, and AUTO2 wasn't tried ([ISO gating](04-custom-slots.md#iso-gating)).
- AUTO3 wasn't tried, and neither was a D-Range Priority change written beside AUTO2, or an ISO code changed to or from AUTO. DR400 beside AUTO2 came later, below. No photo was taken on either bank, no backup followed a power cycle after either restore, and what the camera showed for either bank's Dynamic Range afterward wasn't recorded.

It took files that edited several banks at once: five restores into five, six, or seven banks, and two that put such a restore back. [Measured: X-T50 fw 1.32, 2026-12-21, 2026-12-24, 2026-12-25]

- Each was one upload of one file. Every bank it edited got another name and changes to between 4 and 14 bytes of its settings, and the checksum changed by the sum over all of them.
- On 2026-12-21 the client edited C1–C5 and C7. The next backup, 70 s later, returned C1–C7 identical to the file sent; outside them `0x910`, `0xF6BC`–`0xF6BD`, `0xF724`–`0xF725`, and the checksum differed.
- From that backup it edited C2–C6. The next backup, 38 s later, returned C1–C7 identical to the file sent; outside them `0x910`, `0xF6BC`, `0xF724`–`0xF725`, and the checksum differed.
- From that backup it put back every byte of C2–C6 the restore before had changed, so C1–C7 in the file it sent were those of the backup before that restore. A USB read of C2, less than a minute after the put-back's own backup and before a client wrote C2 over USB, gave all 23 bank properties and the name as put back. The next Bluetooth backup, 46 h after the put-back's own, returned C1 and C3–C7 identical to the file sent; C2 held what the USB write had put there.
- On 2026-12-24 the client edited all seven banks. The next backup, 80 s later, returned C1–C7 identical to the file sent; outside them only `0xF724` differed.
- From that backup it put back every byte of the seven banks. The next backup, 7 min later, returned C1–C7 identical to the file sent, and so to the backup before the restore it undid; outside them `0x90F`, `0x910`, `0xF6BC`–`0xF6BE`, `0xF724`–`0xF725`, and the checksum differed.
- From that backup it edited C2–C7. The next backup, 19 h 37 min later, returned C1–C3, C6, and C7 identical to the file sent. C5 differed only in its Auto entry's [shift](12-settings-file.md#white-balance-shifts), R +2, B −5 in the file and 0, 0 in the backup: a client had written C5 over USB in between, with Auto white balance and a shift of 0, 0, and then written its earlier settings back. Before those writes a USB read gave all 23 of C5's properties and its name as in the file sent. C4 held other settings and another name. A USB read taken before a client's recorded USB writes to C4 already gave them, and no kept file records what first wrote them, so the client's own comparison is the only check of C4 in this restore.
- On 2026-12-25, from that backup, it edited C2–C7 again. No later backup is kept.
- ISO codes changed between restores that no kept restore had written: C3's from 250 to AUTO2 and C5's from 500 to AUTO1 before the first of these, and C1's from AUTO1 to AUTO2 before the restore into all seven.
- None of these files changed an ISO code, and D-Range Priority was Off in every bank of each. The camera's answers during the uploads, a power cycle, a photo, and what the camera showed aren't recorded for any of them. No upload that edited several banks is recorded as stopped partway.

A USB read of every bank the day after the last of them agreed with the file sent. [Measured: X-T50 fw 1.32, 2026-12-26]

- The read came 25 h 40 min after the backup the last restore started from. For each of C1–C7 the 23 bank properties and the name gave what the file stores, by the [stored forms](12-settings-file.md#fields): C2–C7 as that restore sent them, and C1 as the put-back of 2026-12-24 sent it. A second read 13 min later gave the same.
- ISO has no bank property, so the read doesn't cover it.

No kept file records the camera being switched off and on after any of these restores, so none shows what a restore into several banks keeps through a power cycle.

It took edits of C6, so every bank from C1 to C7 has now taken an edit over Bluetooth. [Measured: X-T50 fw 1.32, 2026-12-21, 2026-12-24, 2026-12-25, 2026-12-26]

- C6 was edited only in the files above that edited several banks. It stored `15`, ISO 800, at C6 + `0xA2` in every one, and that byte wasn't written.
- The first edit changed C6 + `0x71` from `03`, DR400, to `00`, Auto, + `0x61` from `10`, Classic Neg., to `0F`, Classic Chrome, + `0x7E` from `00` to `02`, Grain Off, both tones, the Auto entry's [shift](12-settings-file.md#white-balance-shifts) from R +4, B −5 to R +1, B −2, and a 12-character name to a 7-character one. The next backup, 38 s later, held C6 as sent.
- The put-back returned C6 to its first settings and name, and C6 read as put back in every backup kept until its next edit, three days later. The restore into all seven banks, its put-back, and the restore into C2–C7 on 2026-12-24 each changed C6 too, the last to `02`, DR200, and each next backup held C6 as sent.
- The restore of 2026-12-25 changed C6 + `0x71` from `02` to `00`. The USB read of the next day gave `0xD190` = `0xFFFF`, Auto, with C6 selected, and each other property and the name as sent.

It took DR400 and DR Auto written into banks whose file stored AUTO2. [Measured: X-T50 fw 1.32, 2026-12-21, 2026-12-23, 2026-12-24, 2026-12-25, 2026-12-26]

- C2 and C3 held `02` at + `0xA2` and + `0xA5`, AUTO2 in the [ISO codes](12-settings-file.md#fields), and `04`, D-Range Priority Off, at + `0x73`. The restore into C2–C6 on 2026-12-21 changed C2 + `0x71` from `03`, DR400, to `00`, Auto, and C3 + `0x71` from `00` to `03`, with other settings and the names of both, and left the ISO bytes alone. The next backup, 38 s later, held both banks as sent.
- The put-back wrote DR400 into C2 and Auto into C3 again. The USB read of C2 that followed gave `0xD190` = `400` with C2 selected, and the next backup, 46 h later, held C3 as sent.
- On 2026-12-24 the restore into C2–C7 again changed C2 from DR400 to Auto and C3 from Auto to DR400, and the next backup, 19 h 37 min later, held both as sent. The restore of 2026-12-25 changed C2 from Auto to DR400 and left C3 at DR400, and the USB read of the next day gave `400` for both.
- In the same days banks that stored AUTO1 took Auto to DR200 and DR400, DR200 to Auto and DR400, and DR400 to DR200 and Auto, in C5 and C7, with D-Range Priority Off throughout.
- AUTO2's default sensitivity and maximum weren't recorded, no photo was taken on either bank, and what the camera showed for their Dynamic Range wasn't recorded.

It took Kelvin values, white balance modes, and toning written into more banks. [Measured: X-T50 fw 1.32, 2026-12-20, 2026-12-21, 2026-12-23, 2026-12-24, 2026-12-25, 2026-12-26]

- C5, 2026-12-20, in a restore into C5 alone: Color temperature to Auto, with the film simulation and other settings. The next backup, 21 h 44 min later, held C5 as sent but for its ISO code, which had changed from 500 to AUTO1.
- C5, 2026-12-21, in the restore into C2–C6: white balance from Auto White Priority to Color temperature, the Kelvin value from 5000 (`88 13`) to 4900 (`24 13`), and that mode's shift from R +3, B −4 to R +4, B −6. The next backup held all of them, and the put-back returned them.
- C7, 2026-12-23, in a restore into C7 alone: Daylight to Color temperature, 6500 (`64 19`) to 4500 (`94 11`), and the shift from 0, 0 to R −1, B −3, with the film simulation and other settings. The next backup, 66 s later, returned C1–C7 identical to the file sent; outside them only `0xF724`–`0xF725` differed.
- C7 again the same day: Color temperature back to Auto, with the Kelvin value and its shift left alone. A USB read 3 h 46 min later, taken just before a client's recorded USB write to C7, gave the name and 22 of the 23 bank properties as sent; Image Quality read `5`, NORMAL+RAW, where the file stored FINE+RAW. The next backup, 23 h 3 min after the restore's own, held C7 as sent except + `0x64`, which went from `16` to `19`, and the Color temperature entry's shift, which went from R −1, B −3 to 0, 0. The recorded write accounts for neither, and no kept file records what changed them or Image Quality.
- C2, 2026-12-25, in the restore into C2–C7: Auto to Color temperature, 4900 to 5000, and the shift from R +4, B −6 to R 0, B −2. In the same file C5 went from Daylight to Auto Ambience Priority (C5 − `0x12` from `03` to `02`) with that mode's shift from 0, 0 to R −2, B −6. The USB read of the next day gave `0xD199` = `0x8007`, `0xD19C` = `5000`, and 0, −2 for C2, and `0x8021` and −2, −6 for C5.
- C5, 2026-12-24: the restore into all seven banks set the film simulation from PROVIA to ACROS and [Monochromatic Color](12-settings-file.md#fields) from `0C` at + `0x6D` and `19` at + `0x6F`, warm–cool +6 and magenta–green −7, to `12` and `12`, 0 on both axes. The put-back wrote PROVIA, `0C`, and `19` again. Each next backup held C5 as sent.

It also took back a backup it had sent earlier, on a later connection. [Measured: X-T50 fw 1.32, 2026-11-21]

- The client kept a backup's compressed stream and expanded file, and later sent the stream unchanged over a new connection: once 2 min after the backup, and once about 4 h after it, when the camera's file differed from the kept one at `0x910` and the checksum ([bytes that change on their own](12-settings-file.md#bytes-that-change-on-their-own)). Each time: restore state `01 00`, 15 frames, `03 00 FF FF`, then `05 00 FF FF` after the client's `03 00`.
- A download over the same connection straight after each returned the kept file apart from bytes that change on their own: `0xF724` the first time; `0xF6BC`–`0xF6BD` and `0xF724` the second, which put `0x910` and the checksum back.
- The camera was switched off and on after each. After the first, a backup over a new connection returned C1–C7 identical to the kept file; outside them `0x910` and the checksum had changed besides bytes that change on their own. After the second, a backup returned the whole kept file apart from `0xF6BC`–`0xF6BD` and `0xF724`.

It ended an upload whose checksum was off by one with a different state, and a download afterwards held the original checksum. [Measured: X-T50 fw 1.32, 2026-11-21]

- The client took a fresh backup, raised the low byte at `0x108` by one and changed nothing else, compressed the result at zlib level 6, and restored it over the same connection 3.2 s after the backup, framed as above.
- Restore state `01 00`, 15 frames, the first fourteen answered with state 2 and the last with `03 00 FF FF`, as for the files above. After the client's `03 00` result came `00 00 FF FF`, not `05 00 FF FF`. The client wrote nothing more and disconnected. dialin-tools' sequence treats state 0 at the end as a failed restore.
- A download over a new connection 3 s later returned the backup taken before the upload, not the file sent: the checksum was the original's, and only `0xF724` differed. The download can't tell a file the camera refused from one it ignored, or from one it took and recomputed the checksum of.
- The camera was switched off and on. A backup over a new connection returned C1–C7 identical to the backup taken before the upload; outside them `0x910` and the checksum had changed besides [bytes that change on their own](12-settings-file.md#bytes-that-change-on-their-own).
- What the camera showed on its screen during the upload wasn't recorded. It was tried once.

dialin-tools prepares an edited upload from a fresh backup taken on the same link, keeping both the bytes sent and the expanded file. It changes only the target bank and the checksum, recompresses at zlib level 6 with the camera's header bytes, decompresses the result to compare, uploads, and downloads again to compare every bank. An unchanged upload sends the camera's own bytes and is never recompressed. [Published: dialin-tools, code] On the X-T50, the checksum to adjust is the [incremental rule](12-settings-file.md#checksum).

#### Uploads that didn't finish

It kept its file when a restore stopped before the client's `03 00` result, in each of five runs, and took a normal restore afterwards each time. [Measured: X-T50 fw 1.32, 2026-12-07]

- Stopped after seven of 15 frames by the client's `02 00` (cancel): the camera answered `00 00 FF FF`. Stopped after seven frames by the client ending its connection with no result: the camera sent nothing more. Stopped after the last frame, answered `03 00 FF FF`, by the client ending its connection without `03 00`: the camera sent nothing more.
- After each, the phone's link went down, and on a new connection the camera indicated backup ready at once and returned its file as it was before the restore. Three runs sent the camera's own file back, which can't show whether an upload was applied.
- Two runs sent the file with C7's Sharpness one step changed (C7 + `0x76` and the checksum): one stopped after seven frames, one after the last frame before the client's `03 00`. In both, C7 read back with its old value on a new connection and again after the camera was switched off and on. A file the camera had answered as complete wasn't applied without the client's `03 00`.
- After each run the camera was switched off and on: a backup returned C1–C7 unchanged, and an unchanged restore of the camera's own file ended `05 00 FF FF` and read back as sent.

It held its file as it was after three uploads the client didn't finish. [Measured: X-T50 fw 1.32, 2026-12-07]

- The notes kept of the run say the client was closed during each upload. It had saved the backup and the file for each, and kept no record of how the upload ended: whether any frame had reached the camera, and whether its `03 00` had gone out, isn't known.
- The first would have changed seven of C2's settings and its name. The next backup, 3 min 8 s later, equaled the one before the upload apart from `0xF724`, and the restore into C1 that followed it was taken. The client's own check of this upload came after that restore, and differed from the backup only in C1's bytes and `0xF724`.
- The second would have changed twelve of C1's settings and its name. The client, opened again, downloaded the file and found it as before, under the comparison its restores are held to. The next backup, 35 min later, equaled the one before the upload apart from `0xF6BC`–`0xF6BD` and `0xF724`.
- The third would have changed eight of C2's settings and its name. The client was running again 4 s after it had taken its backup, and its download again matched that backup. The next backup, 12 h later, equaled it apart from `0xF6BC`–`0xF6BD` and `0xF724`–`0xF725`, and the restore into C1 that followed was taken.

It kept its file again when an upload stopped on its own. [Measured: X-T50 fw 1.32, 2026-12-14]

- The first attempt at the restore into C3 at AUTO1, above, stopped after the client had written the restore request and before its `03 00`. The client recorded that much, and neither the frame it had reached nor what stopped it.
- The client's download over a new connection matched the backup taken before the upload, under the comparison its restores are held to. The backup it took for the second attempt, 39 s after the first, equaled the first byte for byte, and the same file sent again was taken.

## Not established

- Whether an X-T50 keeps edits of C2–C6 through a power cycle, which no kept backup covers; whether it takes edits of settings beyond those [restored so far](#what-the-x-t50-did); and how any other body with the secure profile answers an edited file.
- Whether an X-T50 takes an ISO written through the file on a bank other than C1, C3, and C7, at an AUTO, L, or H value, or at a standard value other than 125, 160, 250, and 500; what a bank that stores DR200 below ISO 250 shoots with; and what it does with DR400 in a file whose ISO is below 500, beyond keeping it in C1 at ISO 160 with D-Range Priority at Weak.
- Whether an X-T50 takes a D-Range Priority change written into a bank that stores AUTO2, a Dynamic Range or D-Range Priority change into one that stores AUTO3, or a D-Range Priority turned on in a bank that stores AUTO1.
- Whether a restore that edits several banks lasts through a power cycle; whether one can raise an ISO code or change D-Range Priority as a restore into one bank did; and what the camera keeps if one stops partway.
- What the camera asks for on `ad06c7b7`, why an X-T50 starts a backup only for a client subscribed to it, and whether other bodies with table `ad14d4` do the same.
- What an X-T50's `00 00 FF FF` means: it ended an upload with a wrong checksum after the client's `03 00`, and one the client cancelled after seven frames. Whether it recurs for a wrong checksum, and how a camera answers other faults, such as a wrong transport sum.
- Whether a restore the camera loses power during is discarded as one the client stops.
- The meaning of the second u16 in transaction-state notifications during an upload, beyond the X-T50's count of acknowledged frames.
- Why a connected USB cable makes backup report busy.
- Whether an X-T50 takes a file compressed at a zlib level other than 6, the only level any kept upload used, and what the bytes its Bluetooth file doesn't share with a USB download hold.
- Whether a client can pair with an X-T50 on its own, with no bond already made by XApp, and what ended the [three attempts](#registering) that didn't finish.
- Whether registering from a second phone displaces the first, and what a client must do when the camera forgets the bond.
- How long a client has to wait after registering, and between one transfer and the next. The waits of about 3 s here were the client's choice.

[Open questions](open-questions.md#bluetooth-transfer) lists what would settle each; the one about a bank that stores DR200 below ISO 250 is under [settings backup file](open-questions.md#settings-backup-file).
