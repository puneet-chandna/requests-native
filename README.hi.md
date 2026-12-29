<!-- Requests Native modification notice: this retained file differs from Requests 2.34.2. -->
<p align="center">
  <img src="https://raw.githubusercontent.com/puneet-chandna/requests-native/main/docs/assets/logo.png" alt="Requests Native" width="250">
</p>

<h1 align="center">Requests Native</h1>

<p align="center">
<a href="https://github.com/puneet-chandna/requests-native/blob/main/README.md">English</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.es.md">Español</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.zh-CN.md">简体中文</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.fr.md">Français</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.hi.md">हिन्दी</a> · <a href="https://github.com/puneet-chandna/requests-native/blob/main/README.ja.md">日本語</a>
</p>

<p align="center">
Rust के HTTP इंजन पर चलने वाली Python की <code>requests</code> API, जो असिंक्रोनस और ब्लॉकिंग Rust क्लाइंट के रूप में सीधे भी उपलब्ध है।<br>
कनेक्शन पूलिंग, कॉन्फ़िगर किए जा सकने वाले टाइमआउट, proxy, TLS सेटिंग्स, और अनुरोध व प्रतिक्रिया बॉडी की स्ट्रीमिंग।
</p>

<p align="center">
<a href="https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.2">1.1.2 रिलीज़</a> ·
<a href="https://pypi.org/project/requests-native/">PyPI</a> ·
<a href="https://crates.io/crates/requests-native">crates.io</a> ·
<a href="https://github.com/puneet-chandna/requests-native/blob/main/docs/user/install.rst">इंस्टॉलेशन</a> ·
<a href="https://github.com/puneet-chandna/requests-native/issues">समस्याएँ</a>
</p>

> **1.1.2 में नया:** PyPI पर पहली रिलीज़। इसका कोड [1.1.1](https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.1) जैसा ही है, जिसमें अपलोड के दौरान सर्वर के समय से पहले जवाब देने से होने वाली सुरक्षा खामी ठीक की गई थी और Python व ब्लॉकिंग Rust के लिए दोबारा इस्तेमाल किए गए कनेक्शन तेज़ किए गए थे।

## Rust

**Rust 1.98.1 या उससे नया संस्करण** इस्तेमाल करें और यह जोड़ें:

```toml
[dependencies]
requests-native = "1.1.2"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] } # केवल असिंक्रोनस क्लाइंट के लिए
```

क्रेट का नाम `requests-native` है; इसे `requests_native` नाम से इंपोर्ट करें।
ब्लॉकिंग क्लाइंट डिफ़ॉल्ट रूप से शामिल है।

### असिंक्रोनस

```rust
use requests_native::Client;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::new()?;
    let response = client.get("https://httpbin.org/get").send().await?;
    println!("{}", response.text().await?);
    Ok(())
}
```

### ब्लॉकिंग

```rust
use requests_native::blocking::Client;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::new()?;
    let response = client.get("https://httpbin.org/get").send()?;
    println!("{}", response.text()?);
    Ok(())
}
```

कनेक्शन पूलिंग का फ़ायदा पाने के लिए सभी अनुरोधों में एक ही `Client` इस्तेमाल करें।

## Python

**Python 3.10 या उससे नया संस्करण** चाहिए। इसे एक नए वर्चुअल एनवायरनमेंट में इंस्टॉल करें:

```console
python -m venv .venv
source .venv/bin/activate
# Windows PowerShell पर इसकी जगह यह चलाएँ: .venv\Scripts\Activate.ps1
python -m pip install requests-native
```

पहले से बने wheels इनके लिए उपलब्ध हैं:

- **CPython 3.10 से 3.15:** Linux x86-64 (glibc 2.34 या नया), Windows x86-64 और Apple silicon वाला macOS
- **PyPy 3.11:** Linux x86-64 (glibc 2.34 या नया) और Apple silicon वाला macOS

बाकी सिस्टम पर pip सोर्स कोड से बिल्ड करता है, जिसके लिए [Rust 1.98.1 या नया](https://rustup.rs/) और एक C/C++ कंपाइलर चाहिए।

फिर `requests` की वही API इस्तेमाल करें जिसे आप पहले से जानते हैं:

```python
import requests

with requests.Session() as session:
    response = session.get("https://httpbin.org/get", timeout=10)
    response.raise_for_status()
    print(response.json())
```

इंस्टॉल होने वाला पैकेज `requests-native` **1.1.2** है। Requests के साथ संगतता के लिए `import requests` और
`requests.__version__ == "2.34.2"` वैसे ही रहते हैं।

> [!IMPORTANT]
> **इस एनवायरनमेंट को मूल `requests` से अलग रखें।** दोनों पैकेज एक ही `requests` इंपोर्ट पथ पर इंस्टॉल होते हैं, इसलिए `requests` माँगने वाली कोई निर्भरता इस पैकेज की जगह मूल Requests इंस्टॉल कर सकती है। [इंस्टॉलेशन का विवरण](https://github.com/puneet-chandna/requests-native/blob/main/docs/user/install.rst) देखें।

Windows की मौजूदा जाँचें बिना किसी TLS विफलता के पास होती हैं। कभी-कभी होने वाली एक पुरानी विफलता, [समस्या #1](https://github.com/puneet-chandna/requests-native/issues/1), दोबारा उत्पन्न नहीं की जा सकी और अभी खुली है।

## प्रदर्शन

**Python से, हर कार्यभार की माध्यिका गति दोबारा इस्तेमाल किए गए कनेक्शन पर मूल Requests की 1.26x से 1.64x और अकेले अनुरोधों पर 0.95x से 1.15x रही।**

संस्करण [1.1.1](https://github.com/puneet-chandna/requests-native/releases/tag/v1.1.1), जिसका कोड 1.1.2 जैसा ही है, की तुलना स्थानीय लूपबैक पर मूल Requests 2.34.2 और संस्करण 1.1.0 से की गई: पाँच जोड़ी माप, हर क्लाइंट के लिए 16 समान कार्यभार।

| क्लाइंट | माध्यिका बनाम Requests | सर्वश्रेष्ठ बनाम Requests | शिखर (अनुरोध/सेकंड) | माध्यिका बनाम 1.1.0 |
| --- | --- | --- | --- | --- |
| Rust असिंक्रोनस | 3.25x | 11.35x | 20,216 | 1.02x |
| Rust ब्लॉकिंग | 3.50x | 11.53x | 17,557 | 1.16x |
| Python | 1.20x | 2.33x | 3,195 | 1.97x |

- हर माध्यिका, पाँच जोड़ी मापों में हर कार्यभार के लिए निकाले गए 16 माध्यिका थ्रूपुट अनुपातों का सार है।
- सर्वश्रेष्ठ और शिखर मान किसी एक माप के सबसे ऊँचे मान हैं, सामान्य प्रदर्शन नहीं, और अलग-अलग मापों से मिल सकते हैं।
- लाभ कार्यभार के अनुसार बदलते हैं। तुलना के कुछ आधार माप अस्थिर थे, इसलिए नतीजों में सांख्यिकीय अनिश्चितता है।
- [पद्धति](https://github.com/puneet-chandna/requests-native/blob/main/benchmarks/README.md) और [रिलीज़ के प्रमाण](https://github.com/puneet-chandna/requests-native/blob/main/docs/dev/release-readiness.md) देखें।

## संगतता और विकास

अंतर्निहित `Session` और `HTTPAdapter` का ट्रैफ़िक Rust का नेटिव ट्रांसपोर्ट इस्तेमाल करता है। कस्टम एडैप्टर,
सबक्लास, मंकीपैच या दोबारा कॉन्फ़िगर किए गए `requests` और urllib3 ऑब्जेक्ट, और असमर्थित एक्सटेंशन
नेटिव I/O से पहले Python पर लौट जाते हैं। इसके दो ज्ञात अपवाद हैं:

- `socket.socket`, `socket.getaddrinfo` या urllib3 के `create_connection` को बदलने का **पता नहीं चलता**। इस तरीके से नेटवर्क एक्सेस रोकने, मोड़ने या रिकॉर्ड करने वाले टूल नेटिव अनुरोधों को नहीं देख पाते।
- किसी मौजूदा फ़ंक्शन के `__code__` को सीधे बदलने का पता केवल `REQUESTS_NATIVE_STRICT_ADMISSION=1` के साथ चलता है; [पोर्टिंग गाइड](https://github.com/puneet-chandna/requests-native/blob/main/PORTING.md) देखें।

डिप्लॉय करने से पहले अपने कार्यभार के साथ इंटीग्रेशन की जाँच करें।

[API संगतता सूची](https://github.com/puneet-chandna/requests-native/blob/main/API_COMPATIBILITY.tsv),
[पोर्टिंग गाइड](https://github.com/puneet-chandna/requests-native/blob/main/PORTING.md) और
[योगदान गाइड](https://github.com/puneet-chandna/requests-native/blob/main/.github/CONTRIBUTING.md) देखें।
सुरक्षा कमज़ोरियों की सूचना [सुरक्षा नीति](https://github.com/puneet-chandna/requests-native/blob/main/.github/SECURITY.md) के अनुसार दें।

## श्रेय

Requests Native, [PSF Requests](https://github.com/psf/requests) का
**गैर-आधिकारिक, स्वतंत्र** पुनर्लेखन है, जिसका रखरखाव
[Puneet Chandna](https://github.com/puneet-chandna) करते हैं। इसकी Python Software Foundation
या मूल Requests के रखरखावकर्ताओं से कोई संबद्धता नहीं है और न ही उनका समर्थन प्राप्त है।

यह व्युत्पन्न परियोजना Apache-2.0 लाइसेंस, सूचनाएँ, इतिहास और मूल
योगदानकर्ताओं का रिकॉर्ड बनाए रखती है। [LICENSE](https://github.com/puneet-chandna/requests-native/blob/main/LICENSE), [NOTICE](https://github.com/puneet-chandna/requests-native/blob/main/NOTICE),
[AUTHORS.rst](https://github.com/puneet-chandna/requests-native/blob/main/AUTHORS.rst), [रनटाइम सूचनाएँ](https://github.com/puneet-chandna/requests-native/blob/main/RUST_RUNTIME_NOTICES.html) और
[HISTORY.md](https://github.com/puneet-chandna/requests-native/blob/main/HISTORY.md) देखें।
