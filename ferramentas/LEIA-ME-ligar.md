# Ligar computador remotamente (r16)

Um computador desligado só acorda com um sinal (Wake-on-LAN) mandado de dentro da rede dele. O painel escolhe outro
computador da mesma empresa, ligado e na mesma rede, e pede a ele que mande o sinal. Código: `src/mf_ligar.rs`
(rede e sinal), `src/hbbs_http/sync.rs` (contato com o painel) e `flutter/lib/common/widgets/mf_ligar.dart` (tela).

## O que o programa envia

- **No cadastro (`sysinfo`), o campo `mf_rede`**, da placa que sai para a internet:

  ```json
  { "tipo": "cabo", "ip": "192.168.1.23", "prefixo": 24, "mac": "aa:bb:cc:dd:ee:ff", "roteador": "a50d4b2d" }
  ```

  `tipo` é `cabo`, `wifi` ou `outro`. `roteador` são os 8 primeiros caracteres do SHA-256 de
  `mfsuporte-roteador-v1:` + MAC do roteador: serve só para comparar dois computadores. O IP e o MAC do roteador não
  são enviados. Sem o dado, o campo não vai.
- A rede é conferida a cada 5 min, em outra thread; se mudou, o cadastro é reenviado. Ao iniciar, o primeiro cadastro
  espera por ela até 20 s. Sem rede, confere a cada 30 s; na 5ª falha seguida, volta aos 5 min.
- Se só o roteador deixou de responder, vale o valor anterior e a conferência se repete em 30 s. Na 5ª vez seguida, o
  cadastro vai sem `roteador` e a conferência volta aos 5 min. Sem valor anterior (ao iniciar ou quando a rede volta),
  o cadastro já vai sem `roteador`, com a mesma insistência.
- Se a placa que sai para a internet não for reconhecida (VPN de tipo desconhecido), vai a primeira placa de cabo
  ligada, com IPv4 e roteador.
- **Limitação:** uma VPN com placa TAP se apresenta ao Windows como placa de cabo. Se a internet sair por ela, `mf_rede`
  pode ir com `tipo` `cabo` e o MAC virtual da VPN, e o sinal mandado para esse MAC não liga o computador.
- **No heartbeat, `mf_ligar_feito`**: os números dos pedidos atendidos, até o painel receber.
- Com o acesso desligado ("Fechar" na bandeja, serviço parado ou termos ainda não aceitos sem instalar), nada é
  enviado nem atendido.

## O que o programa aceita

Na resposta do heartbeat, `mf_ligar` com até 2 itens `{ "pid": 12, "mac": "aa:bb:cc:dd:ee:ff", "validade_s": 45 }`.

- Item fora do formato, com `validade_s` fora de 1 a 120, com MAC zerado ou de broadcast é ignorado. Nada do pedido vira
  comando, caminho, texto de tela ou de log (o log mostra só o número do pedido).
- No máximo 6 pedidos em qualquer intervalo de 60 s, sem repetir os últimos 20. Os 2 itens da mesma resposta saem um
  depois do outro. O que passa do limite espera o próximo heartbeat, se o painel ainda o mandar.
- O sinal sai por todas as placas com IPv4, 3 vezes. Só é confirmado se saiu por pelo menos uma.

## Na tela

Aba de grupos, botão direito num computador desligado, com a conta logada. A janela faz o pedido e consulta o painel a
cada 5 s, por até 5 min. Fechar a janela não cancela o pedido. Se o computador não ligar, a janela diz se o sinal saiu
(`enviado_em` do pedido preenchido) ou se nenhum computador da rede o enviou.
