"""Independent immutable DataTree selection and replacement reference model."""
from __future__ import annotations
from dataclasses import dataclass
from fractions import Fraction
import re
from typing import Any, Optional, Tuple, Union


PathPart = Union[str,int]


@dataclass(frozen=True)
class TreeNode:
    kind: str
    value: Any = None

    @staticmethod
    def scalar(value: Any) -> 'TreeNode':
        if value is None:return TreeNode('null')
        if type(value) is bool:return TreeNode('bool',value)
        if type(value) is str:return TreeNode('string',value)
        if type(value) in (int,Fraction):
            number=Fraction(value);denominator=number.denominator
            for factor in (2,5):
                while denominator % factor == 0:denominator//=factor
            if denominator != 1:raise ValueError('DataTree numbers require finite decimal expansion')
            return TreeNode('number',number)
        raise TypeError('unsupported tree scalar')

    @staticmethod
    def sequence(*values: 'TreeNode') -> 'TreeNode':
        if not all(isinstance(value,TreeNode) for value in values):raise TypeError('node list required')
        return TreeNode('list',tuple(values))

    @staticmethod
    def object(*entries: Tuple[str,'TreeNode']) -> 'TreeNode':
        if not all(type(key) is str and isinstance(value,TreeNode) for key,value in entries):raise TypeError('object entries require String keys and nodes')
        if len({key for key,_ in entries})!=len(entries):raise ValueError('duplicate object key')
        return TreeNode('object',tuple(entries))


@dataclass(frozen=True)
class SelectorStep:
    name: str
    index: Optional[int] = None


@dataclass(frozen=True)
class Selector:
    steps: Tuple[SelectorStep,...]


class SelectorError(ValueError):
    def __init__(self,message:str,offset:int):
        super().__init__(message)
        self.offset=offset


@dataclass(frozen=True)
class LocatedNode:
    node: TreeNode
    path: Tuple[PathPart,...]


@dataclass(frozen=True)
class Selection:
    kind: str
    node: Optional[TreeNode] = None
    matches: Tuple[LocatedNode,...] = ()


def compile_selector(source: str) -> Selector:
    if type(source) is not str:raise TypeError('selector source must be String')
    def fail(message,index):raise SelectorError(message,len(source[:index].encode('utf-8')))
    if not source:fail('selector needs a step',0)
    steps=[];offset=0
    while offset<len(source):
        if len(steps)>=512:fail('selector step budget',offset)
        start=offset
        if source[offset]=='*':
            name='*';offset+=1
        else:
            match=re.match(r'[A-Za-z_][A-Za-z0-9_]*',source[offset:])
            if match is None:fail('expected field name or wildcard',offset)
            name=match.group();offset+=len(name)
        index=None
        if offset<len(source) and source[offset]=='[':
            if name=='*':fail('index requires a named list field',offset)
            offset+=1;digits=offset
            while offset<len(source) and '0'<=source[offset]<='9':offset+=1
            if offset==digits:fail('index needs decimal digits',offset)
            if offset>=len(source) or source[offset]!=']':fail('index needs closing bracket',offset)
            if offset-digits>4096:fail('index digit budget',digits)
            index=int(source[digits:offset]);offset+=1
        steps.append(SelectorStep(name,index))
        if offset==len(source):break
        separator=re.match(r'[ \t]*>[ \t]*',source[offset:])
        if separator is None:fail('expected child separator',offset)
        offset+=len(separator.group())
        if offset==len(source):fail('child separator needs another step',offset)
        if offset<=start:raise RuntimeError('selector parser made no progress')
    return Selector(tuple(steps))


def child(node: TreeNode, name: str) -> Optional[TreeNode]:
    if node.kind!='object':return None
    return next((value for key,value in node.value if key==name),None)


def locate(root: TreeNode, selector: Selector, *, budget: int=100000) -> Tuple[LocatedNode,...]:
    if not isinstance(root,TreeNode) or not isinstance(selector,Selector):raise TypeError('typed tree and selector required')
    current=(LocatedNode(root,()),);work=0
    for step in selector.steps:
        following=[]
        for item in current:
            work+=1
            if work>budget:raise ValueError('selector traversal budget')
            if step.name=='*':
                if item.node.kind=='list':children=enumerate(item.node.value)
                elif item.node.kind=='object':children=sorted(item.node.value,key=lambda pair:pair[0])
                else:children=()
                for key,value in children:
                    work+=1
                    if work>budget:raise ValueError('selector traversal budget')
                    following.append(LocatedNode(value,(*item.path,key)))
            else:
                value=child(item.node,step.name)
                if value is None:continue
                path=(*item.path,step.name)
                if step.index is not None:
                    if value.kind!='list' or step.index>=len(value.value):continue
                    value=value.value[step.index];path=(*path,step.index)
                following.append(LocatedNode(value,path))
        current=tuple(following)
    return current


def select_one(root:TreeNode, selector:Selector, *, budget:int=100000)->Selection:
    matches=locate(root,selector,budget=budget)
    if not matches:return Selection('absent')
    if len(matches)==1:return Selection('present',matches[0].node,matches)
    return Selection('ambiguous',matches=matches)


def replace_one(root:TreeNode,selector:Selector,replacement:TreeNode, *, budget:int=100000)->Selection:
    matches=locate(root,selector,budget=budget)
    if not matches:return Selection('missing')
    if len(matches)!=1:return Selection('ambiguous',matches=matches)
    path=matches[0].path;parents=[];current=root
    for part in path:
        parents.append((current,part))
        current=current.value[part] if type(part) is int else child(current,part)
        if current is None:raise RuntimeError('located path changed')
    updated=replacement
    for parent,part in reversed(parents):
        if type(part) is int:
            values=list(parent.value);values[part]=updated
            updated=TreeNode.sequence(*values)
        else:
            updated=TreeNode.object(*[(key,updated if key==part else value) for key,value in parent.value])
    return Selection('replaced',updated,matches)
