// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

import Foundation
import Synchronization

// One exchange per ephemeral session. The host decides whether to follow
// a redirect and what credentials the next request may carry.
final class BackupHTTP: NSObject, URLSessionDataDelegate {
    typealias Completion = @MainActor @Sendable (Data, Data) -> Void
    private let method: String
    private let limit: Int
    private let complete: Completion
    private struct Response {
        var metadata = Data()
        var body = Data()
        var reading = false
        var tooLarge = false
    }
    private let response = Mutex(Response())

    private init(method: String, limit: Int, complete: @escaping Completion) {
        self.method = method
        self.limit = limit
        self.complete = complete
    }

    static func start(_ data: Data, body: Data, complete: @escaping Completion) -> URLSession? {
        guard let spec = try? JSONSerialization.jsonObject(with: data) as? Payload,
              let url = URL(string: spec.string("url"), encodingInvalidCharacters: false),
              url.scheme?.lowercased() == "https", url.user == nil, url.password == nil,
              let headers = spec["headers"] as? [String:String],
              spec.number("limit") <= 32 * 1024 * 1024 else { return nil }
        let method = spec.string("method")
        let delegate = BackupHTTP(method: method, limit: Int(spec.number("limit")), complete: complete)
        let config = URLSessionConfiguration.ephemeral
        config.urlCache = nil
        config.httpShouldSetCookies = false
        config.httpCookieStorage = nil
        config.urlCredentialStorage = nil
        config.timeoutIntervalForRequest = 30
        config.timeoutIntervalForResource = method == "DELETE" ? 90 : 1800
        let session = URLSession(configuration: config, delegate: delegate, delegateQueue: nil)
        var request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData)
        request.httpMethod = method
        for (name, value) in headers { request.setValue(value, forHTTPHeaderField: name) }
        if !body.isEmpty {
            request.setValue(String(body.count), forHTTPHeaderField: "Content-Length")
            request.httpBodyStream = InputStream(data: body)
        }
        session.dataTask(with: request).resume()
        return session
    }

    func urlSession(_ session: URLSession, task: URLSessionTask,
                    willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
                    completionHandler: @escaping @Sendable (URLRequest?) -> Void) {
        completionHandler(nil)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask,
                    needNewBodyStream completionHandler: @escaping @Sendable (InputStream?) -> Void) {
        completionHandler(nil)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask,
                    didReceive raw: URLResponse, completionHandler: @escaping @Sendable (URLSession.ResponseDisposition) -> Void) {
        guard let http = raw as? HTTPURLResponse else { completionHandler(.cancel); return }
        let read = (method == "GET" && http.statusCode == 200) || (method == "PROPFIND" && http.statusCode == 207)
        var result: Payload = ["status": http.statusCode]
        result["etag"] = http.value(forHTTPHeaderField: "ETag")
        result["location"] = http.value(forHTTPHeaderField: "Location")
        let metadata = (try? JSONSerialization.data(withJSONObject: result)) ?? Data()
        let tooLarge = read && http.expectedContentLength > limit
        response.withLock {
            $0.metadata = metadata
            $0.reading = read
            $0.tooLarge = tooLarge
        }
        completionHandler(read && !tooLarge ? .allow : .cancel)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive chunk: Data) {
        let stop = response.withLock { state in
            guard state.reading, !state.tooLarge else { return true }
            guard chunk.count <= limit - state.body.count else { state.tooLarge = true; return true }
            state.body.append(chunk)
            return false
        }
        if stop { dataTask.cancel() }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        session.finishTasksAndInvalidate()
        let certificate: Bool
        switch (error as? URLError)?.code {
        case .serverCertificateUntrusted, .serverCertificateHasUnknownRoot, .serverCertificateHasBadDate,
             .serverCertificateNotYetValid, .secureConnectionFailed: certificate = true
        default: certificate = false
        }
        let interrupted = error != nil
        // Keep a single owned response until the synchronous host copy.
        // Wipe it even when the original command has already been retired.
        Task { @MainActor [self] in
            response.withLock { state in
                defer {
                    state.body.resetBytes(in: state.body.indices)
                    state = Response()
                }
                if state.tooLarge || state.metadata.isEmpty || (state.reading && interrupted) {
                    let reason = state.tooLarge ? "TooLarge" : certificate ? "Certificate" : "Network"
                    complete(Self.failure(reason), Data())
                } else { complete(state.metadata, state.body) }
            }
        }
    }

    static func failure(_ reason: String = "Network") -> Data {
        (try? JSONSerialization.data(withJSONObject: ["error": reason])) ?? Data()
    }
}
