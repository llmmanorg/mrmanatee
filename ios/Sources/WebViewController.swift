import AVFoundation
import UIKit
import WebKit

/// A web view over the server that runs inside this app. The page is the same
/// web front end the desktop program serves; everything it does is in Rust.
/// Music plays in the provider's official embedded player inside that page;
/// the page is loaded from the local server, so the player sees the page's own
/// address as the embedding page and the page passes org.llmman.mrmanatee as
/// widget_referrer.
final class WebViewController: UIViewController, WKNavigationDelegate {
    // Media may start without a tap and plays inline: the embedded player is
    // meant to start by voice command, as on a smart speaker.
    private let web: WKWebView = {
        let config = WKWebViewConfiguration()
        config.allowsInlineMediaPlayback = true
        config.mediaTypesRequiringUserActionForPlayback = []
        return WKWebView(frame: .zero, configuration: config)
    }()

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = UIColor(red: 0.043, green: 0.165, blue: 0.239, alpha: 1)
        web.isOpaque = false
        web.backgroundColor = view.backgroundColor
        web.navigationDelegate = self
        web.frame = view.bounds
        web.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(web)
        startServer()
    }

    private func startServer() {
        let dir = FileManager.default
            .urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].path
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        DispatchQueue.global().async {
            let callbacks = HostCallbacks(launch: hostLaunch, request_microphone: hostRequestMicrophone)
            guard let raw = mrmanatee_start(dir, callbacks) else { return }
            let reply = String(cString: raw)
            mrmanatee_free_string(raw)
            let parts = reply.split(separator: " ", maxSplits: 2).map(String.init)
            DispatchQueue.main.async {
                if parts.count == 3, parts[0] == "OK",
                   let url = URL(string: "http://127.0.0.1:\(parts[1])/#key=\(parts[2])") {
                    // The key travels in the fragment, which no request carries.
                    self.web.load(URLRequest(url: url))
                } else {
                    let label = UILabel(frame: self.view.bounds.insetBy(dx: 24, dy: 80))
                    label.numberOfLines = 0
                    label.textColor = .white
                    label.text = reply.hasPrefix("ERR ") ? String(reply.dropFirst(4)) : reply
                    self.view.addSubview(label)
                }
            }
        }
    }

    // Anything that is not the in-app page opens in the system browser.
    func webView(
        _ webView: WKWebView,
        decidePolicyFor action: WKNavigationAction,
        decisionHandler: @escaping (WKNavigationActionPolicy) -> Void
    ) {
        if let url = action.request.url, url.host != "127.0.0.1", action.navigationType == .linkActivated {
            UIApplication.shared.open(url)
            decisionHandler(.cancel)
        } else {
            decisionHandler(.allow)
        }
    }
}

/// Opens the YouTube Music client (or its web page) for an action given as
/// JSON. iOS hands a music.youtube.com link to the YouTube Music app when it
/// is installed and to the browser otherwise.
private func hostLaunch(_ json: UnsafePointer<CChar>?) -> Int32 {
    guard let json = json,
          let data = String(cString: json).data(using: .utf8),
          let action = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
          let kind = action["kind"] as? String
    else { return 1 }
    let link: String?
    switch kind {
    case "open_url": link = action["url"] as? String
    case "android_play_from_search": link = action["fallback_url"] as? String
    default: return 0
    }
    guard let link = link, let url = URL(string: link) else { return 1 }
    let done = DispatchSemaphore(value: 0)
    var ok = false
    DispatchQueue.main.async {
        UIApplication.shared.open(url, options: [:]) { success in
            ok = success
            done.signal()
        }
    }
    _ = done.wait(timeout: .now() + 10)
    return ok ? 0 : 1
}

/// Asks for microphone access and waits for the answer.
private func hostRequestMicrophone() -> Int32 {
    let done = DispatchSemaphore(value: 0)
    var granted = false
    AVAudioSession.sharedInstance().requestRecordPermission { ok in
        granted = ok
        done.signal()
    }
    _ = done.wait(timeout: .now() + 60)
    if granted {
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playAndRecord, mode: .default, options: [.defaultToSpeaker, .mixWithOthers])
        try? session.setActive(true)
    }
    return granted ? 0 : 1
}
