// HTTPS through URLSession, for the Rust core's fetch callback: Apple's
// TLS, certificate checks and the system's proxy settings. GET only, an
// ephemeral session (no cookies, no cache, no stored credentials), TLS 1.2
// or later, and the same headers from every Mac with the same version of
// tsubame: a User-Agent of that version, and Accept, Accept-Language and
// Accept-Encoding set here, so that none says the user's languages or
// anything else of theirs.
// Every address and every redirect is asked of the core first
// (tsubame_update_allows: https to GitHub's two hosts), at most five
// redirects; a body may not exceed the limit the core gives, and a
// server or proxy that asks for credentials gets none. The one program of
// tsubame on macOS that names URLSession (scripts/check-macho-imports.py).

import Foundation

final class Fetcher: NSObject, URLSessionDataDelegate {
    private var session: URLSession!
    private let queue = OperationQueue()
    private let finished = DispatchSemaphore(value: 0)

    // The fetch in progress: set before its task starts, changed only by
    // the delegate's methods on `queue` while it runs, read once the task
    // has completed (`finished`).
    private var file: FileHandle?
    private var limit: UInt64 = 0
    private var received: UInt64 = 0
    private var status = 0
    private var failure: String?
    private var redirects = 0

    static let mostRedirects = 5

    /// Every request's headers, the same on every Mac.
    static let headers: [String: String] = [
        "User-Agent": "tsubame-update/\(String(cString: tsubame_update_version()))",
        "Accept": "*/*",
        "Accept-Language": "en",
        "Accept-Encoding": "identity",
    ]

    override init() {
        super.init()
        queue.maxConcurrentOperationCount = 1
        let configuration = URLSessionConfiguration.ephemeral
        configuration.httpCookieAcceptPolicy = .never
        configuration.httpShouldSetCookies = false
        configuration.httpCookieStorage = nil
        configuration.urlCredentialStorage = nil
        configuration.urlCache = nil
        configuration.requestCachePolicy = .reloadIgnoringLocalAndRemoteCacheData
        configuration.tlsMinimumSupportedProtocolVersion = .TLSv12
        // A minute without data ends a request; two hours a download, as
        // the Windows updater's task may run (a background job's network
        // may be slowed).
        configuration.timeoutIntervalForRequest = 60
        configuration.timeoutIntervalForResource = 2 * 60 * 60
        configuration.waitsForConnectivity = false
        configuration.httpAdditionalHeaders = Fetcher.headers
        session = URLSession(configuration: configuration, delegate: self, delegateQueue: queue)
    }

    /// GETs `address` into the file `path`: 0 done, 1 not there (404),
    /// 2 failed, with why.
    func fetch(_ address: String, limit: UInt64, into path: String) -> (Int32, String) {
        guard tsubame_update_allows(address), let url = URL(string: address) else {
            return (2, "not an address the updater fetches: \(address)")
        }
        let files = FileManager.default
        try? files.removeItem(atPath: path)
        guard files.createFile(atPath: path, contents: nil, attributes: [.posixPermissions: 0o600]),
              let handle = FileHandle(forWritingAtPath: path)
        else {
            return (2, "\(path) cannot be written")
        }
        file = handle
        self.limit = limit
        received = 0
        status = 0
        failure = nil
        redirects = 0
        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        request.httpShouldHandleCookies = false
        for (name, value) in Fetcher.headers {
            request.setValue(value, forHTTPHeaderField: name)
        }
        session.dataTask(with: request).resume()
        finished.wait()
        try? handle.close()
        file = nil
        if let failure = failure {
            return (2, failure)
        }
        return status == 404 ? (1, "") : (0, "")
    }

    func urlSession(_ session: URLSession, task: URLSessionTask,
                    willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest,
                    completionHandler: @escaping (URLRequest?) -> Void) {
        redirects += 1
        let next = request.url?.absoluteString ?? ""
        guard redirects <= Fetcher.mostRedirects, tsubame_update_allows(next) else {
            failure = redirects > Fetcher.mostRedirects
                ? "more than \(Fetcher.mostRedirects) redirects"
                : "a redirect the updater does not follow: \(next)"
            completionHandler(nil)
            task.cancel()
            return
        }
        completionHandler(request)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask,
                    didReceive challenge: URLAuthenticationChallenge,
                    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        let method = challenge.protectionSpace.authenticationMethod
        if method == NSURLAuthenticationMethodServerTrust {
            // The system's checks of the server's certificate, as they are.
            completionHandler(.performDefaultHandling, nil)
        } else {
            failure = "asked for credentials (\(method)); the updater sends none"
            completionHandler(.cancelAuthenticationChallenge, nil)
        }
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask,
                    didReceive response: URLResponse,
                    completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        guard let http = response as? HTTPURLResponse else {
            failure = "not an HTTP answer"
            completionHandler(.cancel)
            return
        }
        status = http.statusCode
        if status == 404 {
            completionHandler(.cancel)
            return
        }
        guard status == 200 else {
            failure = failure ?? "the server answered \(status)"
            completionHandler(.cancel)
            return
        }
        if http.expectedContentLength > 0 && UInt64(http.expectedContentLength) > limit {
            failure = "longer than \(limit) bytes (\(http.expectedContentLength))"
            completionHandler(.cancel)
            return
        }
        completionHandler(.allow)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard failure == nil else { return }
        received += UInt64(data.count)
        if received > limit {
            failure = "longer than \(limit) bytes"
            dataTask.cancel()
            return
        }
        do {
            try file?.write(contentsOf: data)
        } catch {
            failure = "writing what arrived: \(error.localizedDescription)"
            dataTask.cancel()
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        if failure == nil && status != 404, let error = error {
            failure = error.localizedDescription
        }
        if failure == nil && status != 200 && status != 404 {
            failure = "no answer"
        }
        finished.signal()
    }
}
