// MF Suporte (r14): peças próprias da tela inicial do computador.
// - MfContaRodape: Entrar/Sair no rodapé da coluna esquerda.
// - MfBotaoAdicionar e mfAdicionarDispositivo(): cadastro de um dispositivo no painel (ID, nome e grupo).
// - mfEditarDispositivo(): "Editar" do menu dos dispositivos (nome e grupo no painel).
// Quem decide se a conta pode adicionar ou editar é o servidor; aqui as opções só somem para quem não pode.
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:get/get.dart';

import '../../common.dart';
import '../../models/platform_model.dart';
import '../../models/user_model.dart';
import '../../utils/http_service.dart' as http;
import '../formatter/id_formatter.dart';
import 'login.dart';

/// A busca da lista está aberta: em janela estreita o botão mostra só o ícone, para não cobrir as abas.
final RxBool mfBuscaAberta = false.obs;

class MfContaRodape extends StatelessWidget {
  const MfContaRodape({Key? key}) : super(key: key);

  @override
  Widget build(BuildContext context) {
    if (bind.isDisableAccount()) return const SizedBox.shrink();
    return Obx(() {
      final logado = gFFI.userModel.userName.value.isNotEmpty;
      final nome = gFFI.userModel.displayNameOrUserName;
      return Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          const Divider(height: 1),
          const SizedBox(height: 10),
          if (logado)
            Tooltip(
              message: gFFI.userModel.accountLabelWithHandle,
              child: Row(
                children: [
                  const Icon(Icons.person_outline, size: 18),
                  const SizedBox(width: 6),
                  Expanded(
                    child: Text(nome,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(fontSize: 13)),
                  ),
                ],
              ),
            ).marginOnly(bottom: 8, left: 2, right: 2),
          OutlinedButton.icon(
            onPressed: () => logado ? logOutConfirmDialog() : loginDialog(),
            icon: Icon(logado ? Icons.logout : Icons.login, size: 16),
            label: Text(translate(logado ? 'Logout' : 'mf-login-button'),
                maxLines: 1, overflow: TextOverflow.ellipsis),
          ),
        ],
      ).marginOnly(left: 20, right: 16, bottom: 12, top: 4);
    });
  }
}

class MfBotaoAdicionar extends StatelessWidget {
  const MfBotaoAdicionar({Key? key}) : super(key: key);

  @override
  Widget build(BuildContext context) {
    if (bind.isDisableAccount()) return const SizedBox.shrink();
    final larguraJanela = MediaQuery.of(context).size.width;
    return Obx(() {
      // Deslogado, aparece para todos (abre o login). Logado, só para quem pode adicionar (master e admin).
      final some = gFFI.userModel.userName.value.isNotEmpty &&
          !gFFI.userModel.isAdmin.value;
      if (some) return const SizedBox.shrink();
      final soIcone =
          larguraJanela < 780 || (mfBuscaAberta.value && larguraJanela < 1000);
      final texto = translate('mf-add-device');
      final estilo = OutlinedButton.styleFrom(
        foregroundColor: MyTheme.accent,
        side: const BorderSide(color: MyTheme.accent),
        minimumSize: const Size(0, 28),
        padding: EdgeInsets.symmetric(horizontal: soIcone ? 6 : 10),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        visualDensity: VisualDensity.standard, // a compacta do Windows deixaria o botão com 20 px
      );
      final botao = soIcone
          ? OutlinedButton(
              style: estilo,
              onPressed: mfAdicionarDispositivo,
              child: const Icon(Icons.add, size: 16))
          : OutlinedButton.icon(
              style: estilo,
              onPressed: mfAdicionarDispositivo,
              icon: const Icon(Icons.add, size: 16),
              label: Text(texto, style: const TextStyle(fontSize: 12)));
      return Tooltip(message: texto, child: botao).marginOnly(left: 8);
    });
  }
}

class _Grupo {
  final int id; // 0 = sem grupo
  final String nome;
  _Grupo(this.id, this.nome);
}

class MfFalhaPainel implements Exception {
  final String mensagem;
  final int status; // 0 = sem resposta
  MfFalhaPainel(this.mensagem, [this.status = 0]);
}

/// Pedido ao painel com a conta logada. Sem [corpo] é leitura, a não ser com [enviar] (POST sem corpo).
Future<Map<String, dynamic>> mfPedirAoPainel(String caminho,
    {Object? corpo, bool alterar = false, bool enviar = false}) async {
  final http.Response resp;
  try {
    final uri = Uri.parse('${await bind.mainGetApiServer()}$caminho');
    final cabecalhos = getHttpHeaders();
    cabecalhos['Content-Type'] = 'application/json';
    if (enviar) {
      resp = await http.post(uri, headers: cabecalhos);
    } else if (corpo == null) {
      resp = await http.get(uri, headers: cabecalhos);
    } else {
      resp = await (alterar ? http.put : http.post)(uri,
          headers: cabecalhos, body: jsonEncode(corpo));
    }
  } catch (e) {
    debugPrint('mf dispositivos: sem resposta do painel');
    throw MfFalhaPainel(translate('mf-add-device-error-tip'));
  }
  Map<String, dynamic> dados = {};
  try {
    dados = jsonDecode(decode_http_response(resp)) as Map<String, dynamic>;
  } catch (_) {
    // resposta que não é do painel (proxy, bloqueio): cai na mensagem genérica
  }
  if (const [200, 201, 202].contains(resp.statusCode)) return dados;
  if (resp.statusCode == 401) await gFFI.userModel.reset(resetOther: true);
  final erro = dados['error'];
  throw MfFalhaPainel(
      erro is String && erro.isNotEmpty
          ? erro
          : translate('mf-add-device-error-tip'),
      resp.statusCode);
}

bool _abrindo = false;

/// Abre o login se preciso, busca os grupos no painel e mostra a janela de cadastro.
/// [id] e [nome] já vêm preenchidos quando o "Editar" encontra um dispositivo que ainda não está no painel.
Future<void> mfAdicionarDispositivo(
    {String id = '', String nome = '', VoidCallback? aoSalvar}) async {
  if (_abrindo) return; // clique duplo não abre duas janelas
  _abrindo = true;
  try {
    // Pelo estado, não pelo retorno: com 2FA o loginDialog devolve false mesmo quando o login dá certo.
    if (!gFFI.userModel.isLogin) await loginDialog();
    if (!gFFI.userModel.isLogin) return;
    if (!gFFI.userModel.isAdmin.value) {
      showToast(translate('mf-add-device-denied-tip'));
      return;
    }
    final r = await _buscar('/api/dispositivos/opcoes');
    if (r == null) return;
    await _janela(_grupos(r),
        idInicial: id, nomeInicial: nome, aoSalvar: aoSalvar);
  } catch (e) {
    debugPrint('mf dispositivos: falha ao abrir a janela');
    showToast(translate('mf-add-device-error-tip'));
  } finally {
    _abrindo = false;
  }
}

/// Pedido de leitura com o aviso "Aguardando". null = cancelado ou falhou (a falha já foi mostrada).
/// Só o "não cadastrado" (404) sobe para quem chamou, quando [subir404].
Future<Map<String, dynamic>?> _buscar(String caminho,
    {bool subir404 = false}) async {
  var cancelado = false;
  final aviso = gFFI.dialogManager
      .showLoading(translate('Waiting'), onCancel: () => cancelado = true);
  try {
    final r = await mfPedirAoPainel(caminho);
    return cancelado ? null : r;
  } on MfFalhaPainel catch (e) {
    if (cancelado) return null;
    if (subir404 && e.status == 404) rethrow;
    showToast(e.mensagem);
    return null;
  } finally {
    gFFI.dialogManager.dismissByTag(aviso);
  }
}

List<_Grupo> _grupos(Map<String, dynamic> r) => [
      _Grupo(0, translate('mf-no-group')),
      for (final g in (r['grupos'] as List? ?? const []))
        _Grupo(g['id'] as int, g['nome'] as String),
    ];

final _reIdPainel = RegExp(r'^[A-Za-z0-9_-]{3,32}$');

/// Há conta logada e o ID pode existir no painel? Endereço IP ou ID de outro servidor não existe lá.
bool mfNoPainel(String id) =>
    !bind.isDisableAccount() &&
    gFFI.userModel.isLogin &&
    _reIdPainel.hasMatch(id);

/// A conta pode editar este dispositivo no painel?
bool mfPodeEditar(String id) =>
    mfNoPainel(id) && gFFI.userModel.isAdmin.value;

/// Janela de nome e grupo com o que está no painel. [aoSalvar] recarrega a aba de quem chamou.
Future<void> mfEditarDispositivo(String id, {VoidCallback? aoSalvar}) async {
  if (_abrindo || !mfPodeEditar(id)) return;
  _abrindo = true;
  var cadastrar = false;
  try {
    final r = await _buscar('/api/dispositivos/$id', subir404: true);
    if (r == null) return;
    final grupos = _grupos(r);
    final g = r['grupo'];
    final atual = g == null
        ? grupos.first
        : _Grupo(g['id'] as int, g['nome'] as String);
    // Grupo arquivado não vem na lista: entra aqui para o dispositivo poder continuar nele.
    if (!grupos.any((x) => x.id == atual.id)) grupos.add(atual);
    await _janela(grupos,
        idInicial: id,
        editar: true,
        nomeInicial: r['nome'] as String? ?? '',
        grupoInicial: atual,
        aoSalvar: aoSalvar);
  } on MfFalhaPainel {
    cadastrar = true; // 404: ainda não está no painel
  } catch (e) {
    debugPrint('mf dispositivos: falha ao abrir a edição');
    showToast(translate('mf-add-device-error-tip'));
  } finally {
    _abrindo = false;
  }
  if (cadastrar) {
    showToast(translate('mf-edit-device-missing-tip'));
    // Sugere o nome que o dispositivo tem neste computador.
    final nome = await bind.mainGetPeerOption(id: id, key: 'alias');
    await mfAdicionarDispositivo(id: id, nome: nome, aoSalvar: aoSalvar);
  }
}

/// Nome cadastrado no painel, sem o grupo. O painel manda "Nome · Grupo".
String mfNomeSemGrupo(String nome, String grupo) {
  final fim = ' · $grupo';
  final semGrupo = grupo.isNotEmpty && nome.endsWith(fim)
      ? nome.substring(0, nome.length - fim.length)
      : nome;
  return semGrupo.trim();
}

/// Antes de conectar, guarda neste computador o nome do painel: o título da conexão, Recentes e Favoritos usam ele.
/// Quem não está na lista do painel fica como estava. Nunca impede a conexão.
Future<void> mfGuardarNomeDoPainel(String id) async {
  try {
    final p = gFFI.groupModel.peers.firstWhereOrNull((p) => p.id == id);
    if (p == null) return;
    final nome = mfNomeSemGrupo(p.alias, p.device_group_name);
    if (nome.isEmpty || nome == id) return;
    if (await bind.mainGetPeerOption(id: id, key: 'alias') == nome) return;
    await bind.mainSetPeerAlias(id: id, alias: nome);
  } catch (e) {
    debugPrint('mf dispositivos: falha ao guardar o nome');
  }
}

/// Recentes e Favoritos mostram o nome guardado neste computador: acompanha o do painel. Só para quem já está
/// nessas listas, porque gravar o nome criaria o registro e o dispositivo apareceria em Recentes.
Future<void> _guardarNomeLocal(String id, String nome) async {
  if (await bind.mainPeerExists(id: id)) {
    await bind.mainSetPeerAlias(id: id, alias: nome);
  }
}

Future<void> _janela(List<_Grupo> grupos,
    {String idInicial = '',
    bool editar = false,
    String nomeInicial = '',
    _Grupo? grupoInicial,
    VoidCallback? aoSalvar}) async {
  final inicial = grupoInicial ?? grupos.first;
  final id = IDTextEditingController(text: formatID(idInicial));
  final nome = TextEditingController(text: nomeInicial);
  final grupo = TextEditingController(text: inicial.nome);
  final enviando = false.obs;
  final erroId = ''.obs;
  final erroGrupo = ''.obs;
  final erro = ''.obs;

  await gFFI.dialogManager.show<bool>((setState, close, context) {
    enviar() async {
      if (enviando.value) return;
      erroId.value = '';
      erroGrupo.value = '';
      erro.value = '';
      final rid = editar ? idInicial : id.id.trim();
      if (rid.isEmpty) {
        erroId.value = translate('mf-add-device-id-tip');
        return;
      }
      // O campo aceita digitar para buscar: só vale um grupo que exista na lista.
      final digitado = grupo.text.trim().toLowerCase();
      final escolhido =
          grupos.firstWhereOrNull((g) => g.nome.trim().toLowerCase() == digitado);
      if (escolhido == null) {
        erroGrupo.value = translate('mf-add-device-group-tip');
        return;
      }
      enviando.value = true;
      try {
        final novoNome = nome.text.trim();
        final novoGrupo = escolhido.id == 0 ? null : escolhido.id;
        if (editar) {
          // Só vai o que mudou: não desfaz uma troca feita no site enquanto a janela estava aberta.
          final mudou = {
            if (novoNome != nomeInicial.trim()) 'nome': novoNome,
            if (escolhido.id != inicial.id) 'grupo_id': novoGrupo,
          };
          if (mudou.isNotEmpty) {
            await mfPedirAoPainel('/api/dispositivos/$rid',
                corpo: mudou, alterar: true);
          }
        } else {
          await mfPedirAoPainel('/api/dispositivos', corpo: {
            'rustdesk_id': rid,
            'nome': novoNome,
            'grupo_id': novoGrupo,
          });
        }
        // Sem nome no painel e sem mexer nele, o nome dado só neste computador fica como está.
        if (novoNome.isNotEmpty || (editar && nomeInicial.trim().isNotEmpty)) {
          await _guardarNomeLocal(rid, novoNome);
        }
        close(true);
        showToast(translate(
            editar ? 'mf-edit-device-ok-tip' : 'mf-add-device-ok-tip'));
        aoSalvar?.call();
        await UserModel.updateOtherModels();
      } on MfFalhaPainel catch (e) {
        erro.value = e.mensagem;
      } finally {
        enviando.value = false;
      }
    }

    cancelar() {
      if (!enviando.value) close();
    }

    Widget rotulo(String t) =>
        Text(t, style: const TextStyle(fontSize: 13)).marginOnly(bottom: 4);

    return CustomAlertDialog(
      title: Text(translate(editar ? 'mf-edit-device' : 'mf-add-device')),
      contentBoxConstraints: const BoxConstraints(minWidth: 360, maxWidth: 360),
      content: Obx(() => Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              rotulo(translate('ID')),
              TextField(
                controller: id,
                autofocus: !editar && idInicial.isEmpty,
                enabled: !editar && !enviando.value,
                inputFormatters: [
                  LengthLimitingTextInputFormatter(40),
                  IDTextInputFormatter(),
                ],
                decoration: InputDecoration(
                    errorText: erroId.value.isEmpty ? null : erroId.value,
                    errorMaxLines: 3),
              ).marginOnly(bottom: 12),
              rotulo(translate('Name')),
              TextField(
                controller: nome,
                autofocus: editar || idInicial.isNotEmpty,
                enabled: !enviando.value,
                inputFormatters: [LengthLimitingTextInputFormatter(120)],
              ).marginOnly(bottom: 12),
              rotulo(translate('Group')),
              DropdownMenu<int>(
                width: 360,
                menuHeight: 240,
                enabled: !enviando.value,
                enableFilter: true,
                // Busca própria: a do Flutter 3.24.5 quebra o campo quando o filtro encurta a lista.
                searchCallback: (itens, texto) {
                  final t = texto.trim().toLowerCase();
                  if (t.isEmpty) return null;
                  var i = itens
                      .indexWhere((e) => e.label.trim().toLowerCase() == t);
                  if (i < 0) {
                    i = itens
                        .indexWhere((e) => e.label.toLowerCase().contains(t));
                  }
                  return i < 0 ? null : i;
                },
                requestFocusOnTap: true,
                controller: grupo,
                initialSelection: inicial.id,
                errorText: erroGrupo.value.isEmpty ? null : erroGrupo.value,
                dropdownMenuEntries: grupos
                    .map((g) => DropdownMenuEntry(value: g.id, label: g.nome))
                    .toList(),
              ),
              if (erro.value.isNotEmpty)
                Text(erro.value,
                        style: TextStyle(
                            fontSize: 13,
                            color: Theme.of(context).colorScheme.error))
                    .marginOnly(top: 12),
              if (enviando.value)
                const LinearProgressIndicator().marginOnly(top: 12),
            ],
          )),
      actions: [
        dialogButton('Cancel', onPressed: cancelar, isOutline: true),
        dialogButton(editar ? 'Save' : 'Add', onPressed: enviar),
      ],
      onSubmit: enviar,
      onCancel: cancelar,
    );
  });
}
