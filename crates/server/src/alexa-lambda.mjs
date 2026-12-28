// Tzolkin Gestão: a ponte entre a Alexa e a sua nuvem. Cole no Lambda e clique em Deploy.
// A Alexa só fala com o Lambda; ele repassa o pedido e devolve a resposta da nuvem.
const NUVEM = "__URL__/api/v1/alexa";
const CHAVE = "__CHAVE__";

export const handler = async (event) => {
  const answer = await fetch(NUVEM, {
    method: "POST",
    headers: { "Content-Type": "application/json", Authorization: `Bearer ${CHAVE}` },
    body: JSON.stringify(event),
    signal: AbortSignal.timeout(7000),
  });
  if (!answer.ok) throw new Error(`A nuvem respondeu ${answer.status}`);
  return answer.json();
};
