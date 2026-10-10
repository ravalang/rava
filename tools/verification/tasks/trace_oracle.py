"""Independent event accounting for finite bounded task admission and settlement."""
from __future__ import annotations
from dataclasses import dataclass
from typing import Iterable

@dataclass(frozen=True)
class ExpectedBatch:
    count:int
    maximum:int
    stop_on_imperfect:bool=False

def verify_trace(batch:ExpectedBatch,events:Iterable[dict],settled:dict[int,str],unstarted:list[int],uncertain:list[int]):
    if batch.count<0 or batch.maximum<0:raise ValueError('Counts must be nonnegative')
    active=set();admitted=set();completed={};stopped=False;maximum_live=0;next_index=0
    for event in events:
        kind=event.get('kind')
        if kind=='admitted':
            index=event['index']
            if stopped or batch.maximum==0:raise ValueError('Work admitted after the admission boundary')
            if index!=next_index or index>=batch.count:raise ValueError('Admission must follow the input sequence')
            if index in admitted:raise ValueError('Job admitted more than once')
            admitted.add(index);active.add(index);next_index+=1;maximum_live=max(maximum_live,len(active))
            if len(active)>batch.maximum:raise ValueError('Concurrency bound exceeded')
        elif kind=='settled':
            index=event['index'];outcome=event['outcome']
            if index not in active:raise ValueError('Only an active admitted job can settle')
            if outcome not in ('perfect','imperfect'):raise ValueError('A settled job needs its typed outcome')
            active.remove(index);completed[index]=outcome
            if batch.stop_on_imperfect and outcome=='imperfect':stopped=True
        elif kind in ('cancel-requested','host-interruption'):
            stopped=True
        elif kind=='externally-uncertain':
            index=event['index']
            if index not in active:raise ValueError('Uncertain job must have been admitted')
            active.remove(index)
        else:raise ValueError('Unknown scheduler event')
    if active:raise ValueError('Report omits running jobs')
    if completed!=settled:raise ValueError('Settled outcomes were changed or dropped')
    if len(unstarted)!=len(set(unstarted)) or len(uncertain)!=len(set(uncertain)):raise ValueError('Duplicate reported job')
    if set(settled)&set(unstarted) or set(settled)&set(uncertain) or set(unstarted)&set(uncertain):raise ValueError('A job belongs to one final partition')
    if set(settled)|set(unstarted)|set(uncertain)!=set(range(batch.count)):raise ValueError('The report must account for every input index')
    if set(unstarted)!=set(range(next_index,batch.count)):raise ValueError('Unstarted jobs must equal the unadmitted suffix')
    if set(settled)|set(uncertain)!=admitted:raise ValueError('Admitted jobs must retain settlement or uncertainty')
    return {'admitted':len(admitted),'settled':len(completed),'unstarted':len(unstarted),'uncertain':len(uncertain),'maximum_live':maximum_live}
