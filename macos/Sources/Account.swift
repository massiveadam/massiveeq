import SwiftUI

struct SyncResult: Decodable { let changed: Bool }

struct SyncStatus: Decodable, Equatable {
    var signedIn = false
    var email: String?
    var server = "https://sync.massiveeq.org"
    var lastSync: UInt64?
    var lastError: String?

    enum CodingKeys: String, CodingKey {
        case signedIn = "signed_in", email, server, lastSync = "last_sync", lastError = "last_error"
    }
}

struct AccountPanel: View {
    @ObservedObject var model: AppModel
    @State private var email = ""
    @State private var code = ""
    @State private var server = ""
    @State private var confirmDelete = false
    @State private var confirmServer = false
    @FocusState private var focus: Field?

    private enum Field: Hashable { case email, code, server }

    private var enteredEmail: String { email.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var enteredCode: String { code.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var validCode: Bool {
        enteredCode.count == 6 && enteredCode.allSatisfy { $0.isASCII && $0.isNumber }
    }

    var body: some View {
        EditorPopover(title: "Sync profiles", width: 340) {
            VStack(alignment: .leading, spacing: 12) {
                if model.syncStatus.signedIn {
                    account
                } else {
                    signIn
                }
            }
            .disabled(model.accountBusy)

            if model.accountBusy {
                ProgressView("Working…").controlSize(.small)
            }
            if let error = model.accountError ?? model.syncStatus.lastError {
                Text(error).foregroundStyle(Display.red).textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Rectangle().fill(Display.edge).frame(height: 1)
            syncServer.disabled(model.accountBusy)
            HStack(spacing: 14) {
                Link("Privacy", destination: URL(string: "https://massiveeq.org/privacy")!)
                Link("Support MassiveEQ", destination: URL(string: "https://liberapay.com/massiveadam")!)
            }
            .font(.system(size: 12))
            .foregroundStyle(Display.dim)
        }
        .tint(Display.gain)
        .onAppear {
            server = model.syncStatus.server
            focus = model.pendingSignInEmail == nil ? .email : .code
        }
        .onChange(of: model.syncStatus.server) { _, address in server = address }
        .onChange(of: model.pendingSignInEmail) { _, pending in
            code = ""
            focus = pending == nil ? .email : .code
        }
        .alert("Delete your account?", isPresented: $confirmDelete) {
            Button("Cancel", role: .cancel) {}
            Button("Delete Account", role: .destructive) { model.accountRequest("delete_account") }
        } message: {
            Text("This deletes your synced profiles from the server and signs out every device. Profiles saved on your devices stay.")
        }
        .alert("Change the sync server?", isPresented: $confirmServer) {
            Button("Cancel", role: .cancel) {}
            Button("Change Server", role: .destructive, action: applyServer)
        } message: {
            Text("Changing servers signs you out on this Mac.")
        }
    }

    private var account: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let email = model.syncStatus.email { Text(email).textSelection(.enabled) }
            if let lastSync = model.syncStatus.lastSync {
                EditorMenuHelp("Last synced \(Date(timeIntervalSince1970: Double(lastSync) / 1000).formatted(.dateTime.month().day().hour().minute()))")
            } else {
                EditorMenuHelp("Waiting for the first sync.")
            }
            if model.dirty {
                EditorMenuHelp("Save or discard your current edits before syncing.")
            }
            HStack(spacing: 8) {
                Button("Sync Now", action: model.syncProfiles)
                    .buttonStyle(EditorMenuAction(primary: true))
                    .disabled(model.dirty)
                Button("Sign Out") { model.accountRequest("sign_out") }
                    .buttonStyle(EditorMenuAction())
            }
            Button("Delete Account…", role: .destructive) { confirmDelete = true }
                .buttonStyle(.plain)
                .font(.system(size: 12))
                .foregroundStyle(Display.dim)
                .padding(.top, 3)
        }
    }

    private var signIn: some View {
        VStack(alignment: .leading, spacing: 9) {
            if let address = model.pendingSignInEmail {
                EditorMenuHelp("Enter the six-digit code sent to \(address).")
                field("Email code", placeholder: "6 digits", text: $code, id: .code)
                    .onSubmit { if validCode { model.verifySignInCode(enteredCode) } }
                Button {
                    model.verifySignInCode(enteredCode)
                } label: {
                    Text("Sign In").frame(maxWidth: .infinity)
                }
                .buttonStyle(EditorMenuAction(primary: true))
                .disabled(!validCode)
                HStack(spacing: 8) {
                    Button("Resend Code") { model.sendSignInCode(to: address) }
                        .buttonStyle(EditorMenuAction())
                    Button("Change Email") {
                        email = address
                        model.clearSignInCode()
                    }
                    .buttonStyle(EditorMenuAction())
                }
            } else {
                EditorMenuHelp("Use the same email on each device to share your EQ profiles.")
                field("Email address", placeholder: "you@example.com", text: $email, id: .email)
                    .onSubmit { if enteredEmail.contains("@") { model.sendSignInCode(to: enteredEmail) } }
                Button {
                    model.sendSignInCode(to: enteredEmail)
                } label: {
                    Text("Send Sign-In Code").frame(maxWidth: .infinity)
                }
                .buttonStyle(EditorMenuAction(primary: true))
                .disabled(!enteredEmail.contains("@"))
            }
        }
    }

    private var syncServer: some View {
        DisclosureGroup {
            VStack(alignment: .leading, spacing: 8) {
                field("HTTPS address", placeholder: "https://sync.massiveeq.org", text: $server, id: .server)
                Button("Apply Server") {
                    if model.syncStatus.signedIn { confirmServer = true }
                    else { applyServer() }
                }
                .buttonStyle(EditorMenuAction())
                .disabled(server == model.syncStatus.server)
            }
            .padding(.top, 8)
        } label: {
            Text("Sync server").font(.system(size: 12)).foregroundStyle(Display.dim)
        }
    }

    private func field(_ title: String, placeholder: String, text: Binding<String>, id: Field) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(title).font(.system(size: 12, weight: .medium)).accessibilityHidden(true)
            TextField(title, text: text, prompt: Text(placeholder).foregroundStyle(Display.dim))
                .textFieldStyle(.plain)
                .focused($focus, equals: id)
                .focusEffectDisabled()
                .padding(.horizontal, 9)
                .frame(height: 32)
                .background(Display.black)
                .overlay {
                    Rectangle().strokeBorder(focus == id ? Display.gain : Display.edge)
                        .allowsHitTesting(false)
                }
        }
    }

    private func applyServer() {
        guard let url = URL(string: server.trimmingCharacters(in: .whitespacesAndNewlines)),
              url.scheme == "https", url.host != nil, url.user == nil, url.password == nil,
              url.query == nil, url.fragment == nil else {
            model.accountError = "Enter a valid HTTPS server address."
            return
        }
        model.accountRequest("set_server", ["server": url.absoluteString]) {
            model.clearSignInCode()
        }
    }
}
