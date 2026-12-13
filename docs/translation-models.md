# Offline translation models

MailCraft downloads the selected Argos archive and its source-language sentence splitter only
when requested in File › Translation. It checks both against the SHA-256 values pinned in the
desktop code before installing them. MailCraft does not bundle these files or send email text to
either download host.

Argos Open Tech confirms that the models it trained are available under CC0 and identifies the
packages derived from OPUS-MT. The OPUS-MT project licenses those original weights under CC BY 4.0.
The archive README identifies the original authors, Jörg Tiedemann and Santhosh Thottingal, and
records the Argos conversion. German uses archived 1.9 packages whose READMEs explicitly identify
the OPUS-MT licence. [Argos model audit](https://community.libretranslate.com/t/model-licenses-for-argos-translate/2442),
[OPUS-MT model licence](https://github.com/Helsinki-NLP/OPUS-MT-train/blob/master/models/LICENSE).

| Direction | Pinned Argos archive | Translation model licence |
| --- | --- | --- |
| en → zh | [translate-en_zh-1_9.argosmodel](https://argos-net.com/v1/translate-en_zh-1_9.argosmodel) | `CC-BY-4.0` |
| zh → en | [translate-zh_en-1_9.argosmodel](https://argos-net.com/v1/translate-zh_en-1_9.argosmodel) | `CC-BY-4.0` |
| en → cs | [translate-en_cs-1_9_6.argosmodel](https://argos-net.com/v1/translate-en_cs-1_9_6.argosmodel) | `CC-BY-4.0` |
| cs → en | [translate-cs_en-1_9_6.argosmodel](https://argos-net.com/v1/translate-cs_en-1_9_6.argosmodel) | `CC-BY-4.0` |
| en → nl | [translate-en_nl-1_8.argosmodel](https://argos-net.com/v1/translate-en_nl-1_8.argosmodel) | `CC-BY-4.0` |
| nl → en | [translate-nl_en-1_8.argosmodel](https://argos-net.com/v1/translate-nl_en-1_8.argosmodel) | `CC-BY-4.0` |
| en → fr | [translate-en_fr-1_9.argosmodel](https://argos-net.com/v1/translate-en_fr-1_9.argosmodel) | `CC-BY-4.0` |
| fr → en | [translate-fr_en-1_9.argosmodel](https://argos-net.com/v1/translate-fr_en-1_9.argosmodel) | `CC-BY-4.0` |
| en → de | [translate-en_de-1_9.argosmodel](https://data.argosopentech.com/argospm/v1/translate-en_de-1_9.argosmodel) | `CC-BY-4.0` |
| de → en | [translate-de_en-1_9.argosmodel](https://data.argosopentech.com/argospm/v1/translate-de_en-1_9.argosmodel) | `CC-BY-4.0` |
| en → he | [translate-en_he-1_5.argosmodel](https://argos-net.com/v1/translate-en_he-1_5.argosmodel) | `CC0-1.0` |
| he → en | [translate-he_en-1_5.argosmodel](https://argos-net.com/v1/translate-he_en-1_5.argosmodel) | `CC0-1.0` |
| en → hu | [translate-en_hu-1_9.argosmodel](https://argos-net.com/v1/translate-en_hu-1_9.argosmodel) | `CC-BY-4.0` |
| hu → en | [translate-hu_en-1_9.argosmodel](https://argos-net.com/v1/translate-hu_en-1_9.argosmodel) | `CC-BY-4.0` |
| en → it | [translate-en_it-1_0.argosmodel](https://argos-net.com/v1/translate-en_it-1_0.argosmodel) | `CC0-1.0` |
| it → en | [translate-it_en-1_0.argosmodel](https://argos-net.com/v1/translate-it_en-1_0.argosmodel) | `CC0-1.0` |
| en → ja | [translate-en_ja-1_1.argosmodel](https://argos-net.com/v1/translate-en_ja-1_1.argosmodel) | `CC0-1.0` |
| ja → en | [translate-ja_en-1_1.argosmodel](https://argos-net.com/v1/translate-ja_en-1_1.argosmodel) | `CC0-1.0` |
| en → pl | [translate-en_pl-1_9.argosmodel](https://argos-net.com/v1/translate-en_pl-1_9.argosmodel) | `CC-BY-4.0` |
| pl → en | [translate-pl_en-1_9.argosmodel](https://argos-net.com/v1/translate-pl_en-1_9.argosmodel) | `CC-BY-4.0` |
| en → ro | [translate-en_ro-1_9.argosmodel](https://argos-net.com/v1/translate-en_ro-1_9.argosmodel) | `CC-BY-4.0` |
| ro → en | [translate-ro_en-1_9.argosmodel](https://argos-net.com/v1/translate-ro_en-1_9.argosmodel) | `CC-BY-4.0` |
| en → sl | [translate-en_sl-1_9.argosmodel](https://argos-net.com/v1/translate-en_sl-1_9.argosmodel) | `CC-BY-4.0` |
| sl → en | [translate-sl_en-1_9.argosmodel](https://argos-net.com/v1/translate-sl_en-1_9.argosmodel) | `CC-BY-4.0` |
| en → es | [translate-en_es-1_0.argosmodel](https://argos-net.com/v1/translate-en_es-1_0.argosmodel) | `CC0-1.0` |
| es → en | [translate-es_en-1_9.argosmodel](https://argos-net.com/v1/translate-es_en-1_9.argosmodel) | `CC-BY-4.0` |

Every direction also uses the MiniSBD v0.0.1 ONNX sentence splitter for its source language.
[MiniSBD](https://github.com/LibreTranslate/MiniSBD) publishes these conversions of Stanford
Stanza tokenizer models under its AGPLv3 project licence. See the [release and source](https://github.com/LibreTranslate/MiniSBD/releases/tag/v0.0.1)
and the [Stanza project](https://github.com/stanfordnlp/stanza) for attribution and upstream details.
